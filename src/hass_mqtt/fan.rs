use crate::ble::{h7105_celsius_to_fahrenheit_hundredths, H7105FanMode, H7105OscillationConfig};
use crate::hass_mqtt::base::{Device, EntityConfig, Origin};
use crate::hass_mqtt::instance::{publish_entity_config, EntityInstance};
use crate::hass_mqtt::number::NumberConfig;
use crate::hass_mqtt::select::SelectConfig;
use crate::hass_mqtt::sensor::SensorConfig;
use crate::hass_mqtt::switch::SwitchConfig;
use crate::service::device::Device as ServiceDevice;
use crate::service::hass::{availability_topic, topic_safe_id, HassClient};
use crate::service::state::StateHandle;
use async_trait::async_trait;
use mosquitto_rs::router::{Params, Payload, State};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Clone, Debug)]
pub struct FanConfig {
    #[serde(flatten)]
    pub base: EntityConfig,
    pub command_topic: String,
    pub state_topic: String,
    pub percentage_command_topic: String,
    pub percentage_state_topic: String,
    pub preset_mode_command_topic: String,
    pub preset_mode_state_topic: String,
    pub preset_modes: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oscillation_command_topic: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oscillation_state_topic: Option<String>,
    pub payload_on: String,
    pub payload_off: String,
    pub payload_oscillation_on: String,
    pub payload_oscillation_off: String,
    pub payload_available: String,
    pub speed_range_min: u8,
    pub speed_range_max: u8,
    pub optimistic: bool,
}

#[derive(Clone)]
pub struct H7105Fan {
    config: FanConfig,
    device_id: String,
    state: StateHandle,
}

fn topic(device: &ServiceDevice, suffix: &str) -> String {
    format!("gv2mqtt/fan/{}/{suffix}", topic_safe_id(device))
}

impl H7105Fan {
    pub fn new(device: &ServiceDevice, state: &StateHandle) -> Self {
        Self {
            config: FanConfig {
                base: EntityConfig {
                    availability_topic: availability_topic(),
                    name: None,
                    device_class: None,
                    origin: Origin::default(),
                    device: Device::for_device(device),
                    unique_id: format!("gv2mqtt-{}-fan", topic_safe_id(device)),
                    entity_category: None,
                    icon: Some("mdi:fan".to_string()),
                },
                command_topic: topic(device, "command"),
                state_topic: topic(device, "state"),
                percentage_command_topic: topic(device, "speed/command"),
                percentage_state_topic: topic(device, "speed/state"),
                preset_mode_command_topic: topic(device, "preset/command"),
                preset_mode_state_topic: topic(device, "preset/state"),
                preset_modes: H7105FanMode::ALL
                    .into_iter()
                    .map(|mode| mode.name().to_string())
                    .collect(),
                oscillation_command_topic: Some(topic(device, "oscillation/command")),
                oscillation_state_topic: Some(topic(device, "oscillation/state")),
                payload_on: "ON".to_string(),
                payload_off: "OFF".to_string(),
                payload_oscillation_on: "ON".to_string(),
                payload_oscillation_off: "OFF".to_string(),
                payload_available: "online".to_string(),
                speed_range_min: 1,
                speed_range_max: 12,
                optimistic: false,
            },
            device_id: device.id.to_string(),
            state: state.clone(),
        }
    }
}

/// Native Home Assistant fan control for the H7129 purifier.
/// The capability mapping follows fleshinachair/govee2mqtt-revived at
/// 75510474fc0721ba980d328359bfa97a39dac400.
/// Its work-mode commands use the Platform API and must not share the H7105
/// command routes, which encode proprietary BLE packets.
#[derive(Clone)]
pub struct H7129Fan {
    config: FanConfig,
    device_id: String,
    state: StateHandle,
}

impl H7129Fan {
    pub fn new(device: &ServiceDevice, state: &StateHandle) -> anyhow::Result<Self> {
        let info = device
            .http_device_info
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("H7129 Platform API metadata is not available"))?;
        let modes = info
            .capability_by_instance("workMode")
            .and_then(|cap| cap.parameters.as_ref())
            .and_then(|parameters| match parameters {
                crate::platform_api::DeviceParameters::Enum { options } => Some(options),
                _ => None,
            })
            .ok_or_else(|| anyhow::anyhow!("H7129 workMode options are unavailable"))?;
        let preset_modes = modes
            .iter()
            .filter(|mode| !mode.name.eq_ignore_ascii_case("gearMode"))
            .map(|mode| mode.name.to_ascii_lowercase())
            .collect::<Vec<_>>();
        let id = topic_safe_id(device);
        let fan_topic = |suffix: &str| format!("gv2mqtt/h7129/fan/{id}/{suffix}");

        Ok(Self {
            config: FanConfig {
                base: EntityConfig {
                    availability_topic: availability_topic(),
                    name: None,
                    device_class: None,
                    origin: Origin::default(),
                    device: Device::for_device(device),
                    unique_id: format!("gv2mqtt-{id}-h7129-fan"),
                    entity_category: None,
                    icon: Some("mdi:fan".to_string()),
                },
                command_topic: fan_topic("command"),
                state_topic: fan_topic("state"),
                percentage_command_topic: fan_topic("speed/command"),
                percentage_state_topic: fan_topic("speed/state"),
                preset_mode_command_topic: fan_topic("preset/command"),
                preset_mode_state_topic: fan_topic("preset/state"),
                preset_modes,
                oscillation_command_topic: None,
                oscillation_state_topic: None,
                payload_on: "ON".to_string(),
                payload_off: "OFF".to_string(),
                payload_oscillation_on: "ON".to_string(),
                payload_oscillation_off: "OFF".to_string(),
                payload_available: "online".to_string(),
                speed_range_min: 1,
                speed_range_max: 3,
                optimistic: false,
            },
            device_id: device.id.clone(),
            state: state.clone(),
        })
    }

    fn power_topic(&self) -> &str {
        &self.config.state_topic
    }
}

#[async_trait]
impl EntityInstance for H7129Fan {
    async fn publish_config(&self, state: &StateHandle, client: &HassClient) -> anyhow::Result<()> {
        publish_entity_config("fan", state, client, &self.config.base, &self.config).await
    }

    async fn notify_state(&self, client: &HassClient) -> anyhow::Result<()> {
        let device = self
            .state
            .device_by_id(&self.device_id)
            .await
            .expect("device to exist");
        let Some(on) = device
            .get_state_capability_by_instance("powerSwitch")
            .and_then(|cap| cap.state.pointer("/value"))
            .and_then(|value| value.as_u64())
            .map(|value| value != 0)
        else {
            return Ok(());
        };
        client
            .publish(self.power_topic(), if on { "ON" } else { "OFF" })
            .await?;
        let mode = device
            .get_state_capability_by_instance("workMode")
            .and_then(|cap| cap.state.pointer("/value"));
        if let Some(work_mode) = mode
            .and_then(|value| value.get("workMode"))
            .and_then(|value| value.as_i64())
        {
            if work_mode == 1 {
                if let Some(speed) = mode
                    .and_then(|value| value.get("modeValue"))
                    .and_then(|value| value.as_i64())
                {
                    if (1..=3).contains(&speed) {
                        client
                            .publish(&self.config.percentage_state_topic, speed.to_string())
                            .await?;
                    }
                }
                client
                    .publish(&self.config.preset_mode_state_topic, "")
                    .await?;
            } else if let Some(name) = device
                .get_capability_by_instance("workMode")
                .and_then(|cap| cap.parameters.as_ref())
                .and_then(|parameters| match parameters {
                    crate::platform_api::DeviceParameters::Enum { options } => Some(options),
                    _ => None,
                })
                .and_then(|options| {
                    options
                        .iter()
                        .find(|option| option.value.as_i64() == Some(work_mode))
                })
            {
                client
                    .publish(
                        &self.config.preset_mode_state_topic,
                        name.name.to_ascii_lowercase(),
                    )
                    .await?;
                client
                    .publish(&self.config.percentage_state_topic, "0")
                    .await?;
            }
        }
        Ok(())
    }
}

pub async fn mqtt_h7129_power(
    Payload(payload): Payload<String>,
    Params(FanId { id }): Params<FanId>,
    State(state): State<StateHandle>,
) -> anyhow::Result<()> {
    let device = state.resolve_device_for_control(&id).await?;
    anyhow::ensure!(
        device.sku == "H7129",
        "H7129 fan route received {}",
        device.sku
    );
    let on = match payload.as_str() {
        "ON" => true,
        "OFF" => false,
        _ => anyhow::bail!("invalid purifier power payload {payload:?}"),
    };
    state.device_power_on(&device, on).await?;
    state.poll_iot_api(&device).await?;
    Ok(())
}

pub async fn mqtt_h7129_speed(
    Payload(payload): Payload<String>,
    Params(FanId { id }): Params<FanId>,
    State(state): State<StateHandle>,
) -> anyhow::Result<()> {
    let device = state.resolve_device_for_control(&id).await?;
    anyhow::ensure!(
        device.sku == "H7129",
        "H7129 fan route received {}",
        device.sku
    );
    let mode_value = h7129_speed_level(payload.parse()?)?;
    state
        .humidifier_set_parameter(&device, 1, mode_value)
        .await?;
    state.poll_iot_api(&device).await?;
    Ok(())
}

fn h7129_speed_level(value: i64) -> anyhow::Result<i64> {
    anyhow::ensure!((1..=3).contains(&value), "invalid H7129 fan speed {value}");
    Ok(value)
}

pub async fn mqtt_h7129_preset(
    Payload(payload): Payload<String>,
    Params(FanId { id }): Params<FanId>,
    State(state): State<StateHandle>,
) -> anyhow::Result<()> {
    let device = state.resolve_device_for_control(&id).await?;
    anyhow::ensure!(
        device.sku == "H7129",
        "H7129 fan route received {}",
        device.sku
    );
    let option = device
        .get_capability_by_instance("workMode")
        .and_then(|cap| cap.parameters.as_ref())
        .and_then(|parameters| match parameters {
            crate::platform_api::DeviceParameters::Enum { options } => Some(options),
            _ => None,
        })
        .and_then(|options| {
            options.iter().find(|option| {
                option.name.eq_ignore_ascii_case(&payload)
                    && !option.name.eq_ignore_ascii_case("gearMode")
            })
        })
        .ok_or_else(|| anyhow::anyhow!("unsupported H7129 preset {payload:?}"))?;
    let work_mode = option
        .value
        .as_i64()
        .ok_or_else(|| anyhow::anyhow!("invalid H7129 preset value"))?;
    state
        .humidifier_set_parameter(&device, work_mode, 0)
        .await?;
    state.poll_iot_api(&device).await?;
    Ok(())
}

#[async_trait]
impl EntityInstance for H7105Fan {
    async fn publish_config(&self, state: &StateHandle, client: &HassClient) -> anyhow::Result<()> {
        publish_entity_config("fan", state, client, &self.config.base, &self.config).await
    }

    async fn notify_state(&self, client: &HassClient) -> anyhow::Result<()> {
        let device = self
            .state
            .device_by_id(&self.device_id)
            .await
            .expect("device to exist");
        let fan = device.h7105_fan_state;
        let on = device.device_state().map(|state| state.on).unwrap_or(false);

        client
            .publish(&self.config.state_topic, if on { "ON" } else { "OFF" })
            .await?;
        if let Some(speed) = fan.speed {
            client
                .publish(&self.config.percentage_state_topic, speed.to_string())
                .await?;
        }
        if let Some(mode) = fan.mode {
            client
                .publish(&self.config.preset_mode_state_topic, mode.name())
                .await?;
        }
        if let (Some(oscillating), Some(topic)) = (
            fan.oscillating,
            self.config.oscillation_state_topic.as_deref(),
        ) {
            client
                .publish(topic, if oscillating { "ON" } else { "OFF" })
                .await?;
        }
        Ok(())
    }
}

#[derive(Deserialize)]
pub struct FanId {
    id: String,
}

pub async fn mqtt_h7105_power(
    Payload(payload): Payload<String>,
    Params(FanId { id }): Params<FanId>,
    State(state): State<StateHandle>,
) -> anyhow::Result<()> {
    let device = state.resolve_device_for_control(&id).await?;
    let on = match payload.as_str() {
        "ON" => true,
        "OFF" => false,
        _ => anyhow::bail!("invalid H7105 power payload {payload:?}"),
    };
    state.h7105_set_power(&device, on).await?;
    state.poll_iot_api(&device).await?;
    Ok(())
}

pub async fn mqtt_h7105_speed(
    Payload(payload): Payload<String>,
    Params(FanId { id }): Params<FanId>,
    State(state): State<StateHandle>,
) -> anyhow::Result<()> {
    let device = state.resolve_device_for_control(&id).await?;
    let speed: u8 = payload.parse()?;
    state.h7105_set_speed(&device, speed).await?;
    state.poll_iot_api(&device).await?;
    Ok(())
}

pub async fn mqtt_h7105_preset(
    Payload(payload): Payload<String>,
    Params(FanId { id }): Params<FanId>,
    State(state): State<StateHandle>,
) -> anyhow::Result<()> {
    let mode = H7105FanMode::from_name(&payload)?;
    let device = state.resolve_device_for_control(&id).await?;
    state.h7105_set_mode(&device, mode).await?;
    state.poll_iot_api(&device).await?;
    Ok(())
}

pub async fn mqtt_h7105_oscillation(
    Payload(payload): Payload<String>,
    Params(FanId { id }): Params<FanId>,
    State(state): State<StateHandle>,
) -> anyhow::Result<()> {
    let oscillating = match payload.as_str() {
        "ON" => true,
        "OFF" => false,
        _ => anyhow::bail!("invalid H7105 oscillation payload {payload:?}"),
    };
    let device = state.resolve_device_for_control(&id).await?;
    state.h7105_set_oscillation(&device, oscillating).await?;
    state.poll_iot_api(&device).await?;
    Ok(())
}

#[derive(Clone, Copy)]
pub enum H7105OscillationSide {
    Start,
    End,
}

impl H7105OscillationSide {
    fn topic_name(self) -> &'static str {
        match self {
            Self::Start => "left",
            Self::End => "right",
        }
    }

    fn display_name(self) -> &'static str {
        match self {
            Self::Start => "Oscillation Start Angle",
            Self::End => "Oscillation End Angle",
        }
    }
}

pub struct H7105OscillationAngle {
    config: NumberConfig,
    device_id: String,
    state: StateHandle,
    side: H7105OscillationSide,
}

impl H7105OscillationAngle {
    pub fn all(device: &ServiceDevice, state: &StateHandle) -> [Self; 2] {
        [
            Self::new(device, state, H7105OscillationSide::Start),
            Self::new(device, state, H7105OscillationSide::End),
        ]
    }

    fn new(device: &ServiceDevice, state: &StateHandle, side: H7105OscillationSide) -> Self {
        let side_name = side.topic_name();
        Self {
            config: NumberConfig {
                base: EntityConfig {
                    availability_topic: availability_topic(),
                    name: Some(side.display_name().to_string()),
                    device_class: None,
                    origin: Origin::default(),
                    device: Device::for_device(device),
                    unique_id: format!(
                        "gv2mqtt-{}-oscillation-{side_name}-angle",
                        topic_safe_id(device)
                    ),
                    entity_category: None,
                    icon: Some("mdi:angle-acute".to_string()),
                },
                command_topic: topic(device, &format!("oscillation-angle/{side_name}/command")),
                state_topic: Some(topic(
                    device,
                    &format!("oscillation-angle/{side_name}/state"),
                )),
                min: Some(-75.0),
                max: Some(75.0),
                step: 0.5,
                unit_of_measurement: Some("deg"),
            },
            device_id: device.id.to_string(),
            state: state.clone(),
            side,
        }
    }
}

#[async_trait]
impl EntityInstance for H7105OscillationAngle {
    async fn publish_config(&self, state: &StateHandle, client: &HassClient) -> anyhow::Result<()> {
        self.config.publish(state, client).await
    }

    async fn notify_state(&self, client: &HassClient) -> anyhow::Result<()> {
        let device = self
            .state
            .device_by_id(&self.device_id)
            .await
            .expect("device to exist");
        if let Some(params) = device.h7105_fan_state.oscillation_params {
            let config = H7105OscillationConfig::from_params(params)?;
            let value = match self.side {
                H7105OscillationSide::Start => config.start_degrees(),
                H7105OscillationSide::End => config.end_degrees(),
            };
            self.config
                .notify_state(client, &format_h7105_angle(value))
                .await?;
        }
        Ok(())
    }
}

pub struct H7105OscillationSpeed {
    config: SelectConfig,
    device_id: String,
    state: StateHandle,
}

impl H7105OscillationSpeed {
    pub fn new(device: &ServiceDevice, state: &StateHandle) -> Self {
        Self {
            config: SelectConfig {
                base: EntityConfig {
                    availability_topic: availability_topic(),
                    name: Some("Oscillation Speed".to_string()),
                    device_class: None,
                    origin: Origin::default(),
                    device: Device::for_device(device),
                    unique_id: format!("gv2mqtt-{}-oscillation-speed", topic_safe_id(device)),
                    entity_category: None,
                    icon: Some("mdi:speedometer".to_string()),
                },
                command_topic: topic(device, "oscillation/speed/command"),
                state_topic: topic(device, "oscillation/speed/state"),
                options: vec!["Low".to_string(), "High".to_string()],
            },
            device_id: device.id.to_string(),
            state: state.clone(),
        }
    }
}

#[async_trait]
impl EntityInstance for H7105OscillationSpeed {
    async fn publish_config(&self, state: &StateHandle, client: &HassClient) -> anyhow::Result<()> {
        self.config.publish(state, client).await
    }

    async fn notify_state(&self, client: &HassClient) -> anyhow::Result<()> {
        let device = self
            .state
            .device_by_id(&self.device_id)
            .await
            .expect("device to exist");
        if let Some(params) = device.h7105_fan_state.oscillation_params {
            let speed = H7105OscillationConfig::from_params(params)?.speed;
            client
                .publish(&self.config.state_topic, oscillation_speed_name(speed)?)
                .await?;
        }
        Ok(())
    }
}

fn h7105_angle_to_tenths(value: f32) -> anyhow::Result<i16> {
    anyhow::ensure!(value.is_finite(), "invalid H7105 angle");
    let tenths = (value * 10.0).round();
    anyhow::ensure!(
        (tenths - value * 10.0).abs() < 0.01
            && (-750.0..=750.0).contains(&tenths)
            && (tenths as i16) % 5 == 0,
        "H7105 angles must be -75 through 75 degrees in half-degree steps"
    );
    Ok(tenths as i16)
}

fn format_h7105_angle(value: f32) -> String {
    if value.fract() == 0.0 {
        format!("{value:.0}")
    } else {
        format!("{value:.1}")
    }
}

fn oscillation_speed_name(speed: u8) -> anyhow::Result<&'static str> {
    match speed {
        1 => Ok("Low"),
        3 => Ok("High"),
        _ => anyhow::bail!("invalid H7105 oscillation speed {speed}"),
    }
}

pub struct H7105OscillationSymmetric {
    config: SwitchConfig,
    device_id: String,
    state: StateHandle,
}

impl H7105OscillationSymmetric {
    pub fn new(device: &ServiceDevice, state: &StateHandle) -> Self {
        Self {
            config: SwitchConfig {
                base: EntityConfig {
                    availability_topic: availability_topic(),
                    name: Some("Symmetric Oscillation".to_string()),
                    device_class: None,
                    origin: Origin::default(),
                    device: Device::for_device(device),
                    unique_id: format!("gv2mqtt-{}-oscillation-symmetric", topic_safe_id(device)),
                    entity_category: None,
                    icon: Some("mdi:arrow-left-right".to_string()),
                },
                command_topic: topic(device, "oscillation/symmetric/command"),
                state_topic: topic(device, "oscillation/symmetric/state"),
            },
            device_id: device.id.to_string(),
            state: state.clone(),
        }
    }
}

#[async_trait]
impl EntityInstance for H7105OscillationSymmetric {
    async fn publish_config(&self, state: &StateHandle, client: &HassClient) -> anyhow::Result<()> {
        self.config.publish(state, client).await
    }

    async fn notify_state(&self, client: &HassClient) -> anyhow::Result<()> {
        let device = self
            .state
            .device_by_id(&self.device_id)
            .await
            .expect("device to exist");
        if let Some(params) = device.h7105_fan_state.oscillation_params {
            let symmetric = H7105OscillationConfig::from_params(params)?.flags == 0;
            client
                .publish(
                    &self.config.state_topic,
                    if symmetric { "ON" } else { "OFF" },
                )
                .await?;
        }
        Ok(())
    }
}

#[derive(Deserialize)]
pub struct FanOscillationAngleParams {
    id: String,
    side: String,
}

pub async fn mqtt_h7105_oscillation_angle(
    Payload(value): Payload<f32>,
    Params(FanOscillationAngleParams { id, side }): Params<FanOscillationAngleParams>,
    State(state): State<StateHandle>,
) -> anyhow::Result<()> {
    let value_tenths = h7105_angle_to_tenths(value)?;
    let device = state.resolve_device_for_control(&id).await?;
    let fan = device.h7105_fan_state;
    let mut config = H7105OscillationConfig::from_params(
        fan.oscillation_params
            .ok_or_else(|| anyhow::anyhow!("H7105 oscillation parameters unavailable"))?,
    )?;
    match side.as_str() {
        "left" => {
            config.start_tenths = value_tenths;
            if config.flags == 0 {
                config.end_tenths = -value_tenths;
            }
        }
        "right" => {
            config.end_tenths = value_tenths;
            if config.flags == 0 {
                config.start_tenths = -value_tenths;
            }
        }
        _ => anyhow::bail!("invalid H7105 oscillation side {side:?}"),
    }
    state
        .h7105_set_oscillation_config(&device, fan.oscillating.unwrap_or(false), config)
        .await?;
    state.poll_iot_api(&device).await?;
    Ok(())
}

pub async fn mqtt_h7105_oscillation_speed(
    Payload(payload): Payload<String>,
    Params(FanId { id }): Params<FanId>,
    State(state): State<StateHandle>,
) -> anyhow::Result<()> {
    let speed = match payload.as_str() {
        "Low" => 1,
        "High" => 3,
        _ => anyhow::bail!("invalid H7105 oscillation speed {payload:?}"),
    };
    let device = state.resolve_device_for_control(&id).await?;
    let fan = device.h7105_fan_state;
    let mut config = H7105OscillationConfig::from_params(
        fan.oscillation_params
            .ok_or_else(|| anyhow::anyhow!("H7105 oscillation parameters unavailable"))?,
    )?;
    config.speed = speed;
    state
        .h7105_set_oscillation_config(&device, fan.oscillating.unwrap_or(false), config)
        .await?;
    state.poll_iot_api(&device).await?;
    Ok(())
}

pub async fn mqtt_h7105_oscillation_symmetric(
    Payload(payload): Payload<String>,
    Params(FanId { id }): Params<FanId>,
    State(state): State<StateHandle>,
) -> anyhow::Result<()> {
    let symmetric = match payload.as_str() {
        "ON" => true,
        "OFF" => false,
        _ => anyhow::bail!("invalid H7105 symmetry payload {payload:?}"),
    };
    let device = state.resolve_device_for_control(&id).await?;
    let fan = device.h7105_fan_state;
    let mut config = H7105OscillationConfig::from_params(
        fan.oscillation_params
            .ok_or_else(|| anyhow::anyhow!("H7105 oscillation parameters unavailable"))?,
    )?;
    config.flags = if symmetric { 0 } else { 1 };
    if symmetric {
        let half_span = (config.end_tenths - config.start_tenths) / 2;
        config.start_tenths = -half_span;
        config.end_tenths = half_span;
    }
    state
        .h7105_set_oscillation_config(&device, fan.oscillating.unwrap_or(false), config)
        .await?;
    state.poll_iot_api(&device).await?;
    Ok(())
}

#[derive(Clone, Copy)]
enum H7105AutoNumberKind {
    OnTemperature,
    KeepTemperature,
    OnSpeed,
    KeepSpeed,
    StartAngle,
    EndAngle,
}

impl H7105AutoNumberKind {
    fn field(self) -> &'static str {
        match self {
            Self::OnTemperature => "on-temperature",
            Self::KeepTemperature => "keep-temperature",
            Self::OnSpeed => "on-speed",
            Self::KeepSpeed => "keep-speed",
            Self::StartAngle => "start-angle",
            Self::EndAngle => "end-angle",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::OnTemperature => "Auto On Temperature",
            Self::KeepTemperature => "Auto Keep Temperature",
            Self::OnSpeed => "Auto On Speed",
            Self::KeepSpeed => "Auto Keep Speed",
            Self::StartAngle => "Auto Oscillation Start Angle",
            Self::EndAngle => "Auto Oscillation End Angle",
        }
    }

    fn range(self) -> (f32, f32, f32, Option<&'static str>) {
        match self {
            Self::OnTemperature | Self::KeepTemperature => (10.0, 40.0, 1.0, Some("°C")),
            Self::OnSpeed | Self::KeepSpeed => (1.0, 12.0, 1.0, None),
            Self::StartAngle | Self::EndAngle => (-75.0, 75.0, 0.5, Some("deg")),
        }
    }
}

pub struct H7105AutoNumber {
    config: NumberConfig,
    device_id: String,
    state: StateHandle,
    kind: H7105AutoNumberKind,
}

impl H7105AutoNumber {
    pub fn all(device: &ServiceDevice, state: &StateHandle) -> Vec<Self> {
        [
            H7105AutoNumberKind::OnTemperature,
            H7105AutoNumberKind::KeepTemperature,
            H7105AutoNumberKind::OnSpeed,
            H7105AutoNumberKind::KeepSpeed,
            H7105AutoNumberKind::StartAngle,
            H7105AutoNumberKind::EndAngle,
        ]
        .into_iter()
        .map(|kind| Self::new(device, state, kind))
        .collect()
    }

    fn new(device: &ServiceDevice, state: &StateHandle, kind: H7105AutoNumberKind) -> Self {
        let (min, max, step, unit) = kind.range();
        let field = kind.field();
        Self {
            config: NumberConfig {
                base: EntityConfig {
                    availability_topic: availability_topic(),
                    name: Some(kind.name().to_string()),
                    device_class: None,
                    origin: Origin::default(),
                    device: Device::for_device(device),
                    unique_id: format!("gv2mqtt-{}-auto-{field}", topic_safe_id(device)),
                    entity_category: Some("config".to_string()),
                    icon: None,
                },
                command_topic: topic(device, &format!("auto/{field}/command")),
                state_topic: Some(topic(device, &format!("auto/{field}/state"))),
                min: Some(min),
                max: Some(max),
                step,
                unit_of_measurement: unit,
            },
            device_id: device.id.to_string(),
            state: state.clone(),
            kind,
        }
    }
}

#[async_trait]
impl EntityInstance for H7105AutoNumber {
    async fn publish_config(&self, state: &StateHandle, client: &HassClient) -> anyhow::Result<()> {
        self.config.publish(state, client).await
    }

    async fn notify_state(&self, client: &HassClient) -> anyhow::Result<()> {
        let device = self
            .state
            .device_by_id(&self.device_id)
            .await
            .expect("device to exist");
        let Some(auto) = device.h7105_auto_config_if_available()? else {
            log::debug!(
                "H7105 Auto configuration not available yet for {}; skipping state publication",
                device
            );
            return Ok(());
        };
        let value = match self.kind {
            H7105AutoNumberKind::OnTemperature => auto.on_temperature_c.to_string(),
            H7105AutoNumberKind::KeepTemperature => auto.keep_temperature_c.to_string(),
            H7105AutoNumberKind::OnSpeed => auto.on_speed.to_string(),
            H7105AutoNumberKind::KeepSpeed => auto.keep_speed.to_string(),
            H7105AutoNumberKind::StartAngle => format_h7105_angle(auto.oscillation.start_degrees()),
            H7105AutoNumberKind::EndAngle => format_h7105_angle(auto.oscillation.end_degrees()),
        };
        self.config.notify_state(client, &value).await
    }
}

#[derive(Clone, Copy)]
enum H7105AutoSwitchKind {
    Oscillation,
    Symmetric,
}

pub struct H7105AutoSwitch {
    config: SwitchConfig,
    device_id: String,
    state: StateHandle,
    kind: H7105AutoSwitchKind,
}

impl H7105AutoSwitch {
    pub fn all(device: &ServiceDevice, state: &StateHandle) -> [Self; 2] {
        [
            Self::new(device, state, H7105AutoSwitchKind::Oscillation),
            Self::new(device, state, H7105AutoSwitchKind::Symmetric),
        ]
    }

    fn new(device: &ServiceDevice, state: &StateHandle, kind: H7105AutoSwitchKind) -> Self {
        let (field, name, icon) = match kind {
            H7105AutoSwitchKind::Oscillation => {
                ("oscillation", "Auto Oscillation", "mdi:rotate-3d-variant")
            }
            H7105AutoSwitchKind::Symmetric => (
                "symmetric",
                "Auto Symmetric Oscillation",
                "mdi:arrow-left-right",
            ),
        };
        Self {
            config: SwitchConfig {
                base: EntityConfig {
                    availability_topic: availability_topic(),
                    name: Some(name.to_string()),
                    device_class: None,
                    origin: Origin::default(),
                    device: Device::for_device(device),
                    unique_id: format!("gv2mqtt-{}-auto-{field}", topic_safe_id(device)),
                    entity_category: Some("config".to_string()),
                    icon: Some(icon.to_string()),
                },
                command_topic: topic(device, &format!("auto/{field}/command")),
                state_topic: topic(device, &format!("auto/{field}/state")),
            },
            device_id: device.id.to_string(),
            state: state.clone(),
            kind,
        }
    }
}

#[async_trait]
impl EntityInstance for H7105AutoSwitch {
    async fn publish_config(&self, state: &StateHandle, client: &HassClient) -> anyhow::Result<()> {
        self.config.publish(state, client).await
    }

    async fn notify_state(&self, client: &HassClient) -> anyhow::Result<()> {
        let device = self
            .state
            .device_by_id(&self.device_id)
            .await
            .expect("device to exist");
        let Some(auto) = device.h7105_auto_config_if_available()? else {
            log::debug!(
                "H7105 Auto configuration not available yet for {}; skipping state publication",
                device
            );
            return Ok(());
        };
        let on = match self.kind {
            H7105AutoSwitchKind::Oscillation => auto.oscillating,
            H7105AutoSwitchKind::Symmetric => auto.oscillation.flags == 0,
        };
        client
            .publish(&self.config.state_topic, if on { "ON" } else { "OFF" })
            .await
    }
}

pub struct H7105AutoOscillationSpeed {
    config: SelectConfig,
    device_id: String,
    state: StateHandle,
}

impl H7105AutoOscillationSpeed {
    pub fn new(device: &ServiceDevice, state: &StateHandle) -> Self {
        Self {
            config: SelectConfig {
                base: EntityConfig {
                    availability_topic: availability_topic(),
                    name: Some("Auto Oscillation Speed".to_string()),
                    device_class: None,
                    origin: Origin::default(),
                    device: Device::for_device(device),
                    unique_id: format!("gv2mqtt-{}-auto-oscillation-speed", topic_safe_id(device)),
                    entity_category: Some("config".to_string()),
                    icon: Some("mdi:speedometer".to_string()),
                },
                command_topic: topic(device, "auto/oscillation-speed/command"),
                state_topic: topic(device, "auto/oscillation-speed/state"),
                options: vec!["Low".to_string(), "High".to_string()],
            },
            device_id: device.id.to_string(),
            state: state.clone(),
        }
    }
}

#[async_trait]
impl EntityInstance for H7105AutoOscillationSpeed {
    async fn publish_config(&self, state: &StateHandle, client: &HassClient) -> anyhow::Result<()> {
        self.config.publish(state, client).await
    }

    async fn notify_state(&self, client: &HassClient) -> anyhow::Result<()> {
        let device = self
            .state
            .device_by_id(&self.device_id)
            .await
            .expect("device to exist");
        let Some(auto) = device.h7105_auto_config_if_available()? else {
            log::debug!(
                "H7105 Auto configuration not available yet for {}; skipping state publication",
                device
            );
            return Ok(());
        };
        client
            .publish(
                &self.config.state_topic,
                oscillation_speed_name(auto.oscillation.speed)?,
            )
            .await
    }
}

#[derive(Deserialize)]
pub struct H7105AutoControlParams {
    id: String,
    field: String,
}

pub async fn mqtt_h7105_auto_control(
    Payload(payload): Payload<String>,
    Params(H7105AutoControlParams { id, field }): Params<H7105AutoControlParams>,
    State(state): State<StateHandle>,
) -> anyhow::Result<()> {
    let device = state.resolve_device_for_control(&id).await?;
    let mut auto = device.h7105_auto_config()?;
    let mut packets = device.h7105_fan_state.mode_config_packets[(H7105FanMode::Auto as usize) - 1];
    let packet = packets[0]
        .as_mut()
        .ok_or_else(|| anyhow::anyhow!("H7105 Auto configuration unavailable"))?;

    match field.as_str() {
        "on-temperature" => auto.on_temperature_c = parse_h7105_u8(&payload)?,
        "keep-temperature" => auto.keep_temperature_c = parse_h7105_u8(&payload)?,
        "on-speed" => auto.on_speed = parse_h7105_u8(&payload)?,
        "keep-speed" => auto.keep_speed = parse_h7105_u8(&payload)?,
        "oscillation" => {
            auto.oscillating = parse_on_off(&payload, "Auto oscillation")?;
        }
        "oscillation-speed" => auto.oscillation.speed = parse_oscillation_speed(&payload)?,
        "symmetric" => {
            let symmetric = parse_on_off(&payload, "Auto symmetry")?;
            auto.oscillation.flags = if symmetric { 0 } else { 1 };
            if symmetric {
                center_h7105_oscillation(&mut auto.oscillation);
            }
        }
        "start-angle" => {
            let value = h7105_angle_to_tenths(payload.parse()?)?;
            auto.oscillation.start_tenths = value;
            if auto.oscillation.flags == 0 {
                auto.oscillation.end_tenths = -value;
            }
        }
        "end-angle" => {
            let value = h7105_angle_to_tenths(payload.parse()?)?;
            auto.oscillation.end_tenths = value;
            if auto.oscillation.flags == 0 {
                auto.oscillation.start_tenths = -value;
            }
        }
        _ => anyhow::bail!("invalid H7105 Auto field {field:?}"),
    }
    auto.validate()?;
    let oscillation_params = auto.oscillation.to_params()?;
    packet[3] = auto.on_speed;
    packet[6] = auto.keep_speed;
    packet[9] = u8::from(auto.oscillating);
    packet[10..15].copy_from_slice(&oscillation_params);
    if field == "on-temperature" {
        packet[4..6].copy_from_slice(
            &h7105_celsius_to_fahrenheit_hundredths(auto.on_temperature_c)?.to_be_bytes(),
        );
    }
    if field == "keep-temperature" {
        packet[7..9].copy_from_slice(
            &h7105_celsius_to_fahrenheit_hundredths(auto.keep_temperature_c)?.to_be_bytes(),
        );
    }

    state.h7105_send_mode_config(&device, packets).await?;
    state.poll_iot_api(&device).await?;
    Ok(())
}

#[derive(Clone, Copy)]
enum H7105CustomSensorKind {
    ActiveStage,
    Remaining(u8),
}

pub struct H7105CustomSensor {
    config: SensorConfig,
    device_id: String,
    state: StateHandle,
    kind: H7105CustomSensorKind,
}

impl H7105CustomSensor {
    pub fn all(device: &ServiceDevice, state: &StateHandle) -> [Self; 3] {
        [
            Self::new(device, state, H7105CustomSensorKind::ActiveStage),
            Self::new(device, state, H7105CustomSensorKind::Remaining(1)),
            Self::new(device, state, H7105CustomSensorKind::Remaining(2)),
        ]
    }

    fn new(device: &ServiceDevice, state: &StateHandle, kind: H7105CustomSensorKind) -> Self {
        let (suffix, name, unit, icon) = match kind {
            H7105CustomSensorKind::ActiveStage => (
                "custom-active-stage".to_string(),
                "Custom Active Stage".to_string(),
                None,
                "mdi:format-list-numbered",
            ),
            H7105CustomSensorKind::Remaining(stage) => (
                format!("custom-stage-{stage}-remaining"),
                format!("Custom Stage {stage} Remaining"),
                Some("min"),
                "mdi:timer-outline",
            ),
        };
        let unique_id = format!("gv2mqtt-{}-{suffix}", topic_safe_id(device));
        Self {
            config: SensorConfig {
                base: EntityConfig {
                    availability_topic: availability_topic(),
                    name: Some(name),
                    device_class: None,
                    origin: Origin::default(),
                    device: Device::for_device(device),
                    unique_id: unique_id.clone(),
                    entity_category: Some("diagnostic".to_string()),
                    icon: Some(icon.to_string()),
                },
                state_topic: topic(device, &format!("{suffix}/state")),
                state_class: None,
                unit_of_measurement: unit,
                json_attributes_topic: None,
            },
            device_id: device.id.to_string(),
            state: state.clone(),
            kind,
        }
    }
}

#[async_trait]
impl EntityInstance for H7105CustomSensor {
    async fn publish_config(&self, state: &StateHandle, client: &HassClient) -> anyhow::Result<()> {
        self.config.publish(state, client).await
    }

    async fn notify_state(&self, client: &HassClient) -> anyhow::Result<()> {
        let device = self
            .state
            .device_by_id(&self.device_id)
            .await
            .expect("device to exist");
        let Some(stages) = device.h7105_custom_stages_if_available()? else {
            log::debug!(
                "H7105 Custom configuration not available yet for {}; skipping state publication",
                device
            );
            return Ok(());
        };
        let value = match self.kind {
            H7105CustomSensorKind::ActiveStage => stages
                .iter()
                .find(|stage| stage.active)
                .map(|stage| stage.stage.to_string())
                .unwrap_or_else(|| "0".to_string()),
            H7105CustomSensorKind::Remaining(stage) => stages[(stage - 1) as usize]
                .remaining_minutes
                .map(|minutes| minutes.to_string())
                .unwrap_or_else(|| "unknown".to_string()),
        };
        self.config.notify_state(client, &value).await
    }
}

fn parse_on_off(payload: &str, name: &str) -> anyhow::Result<bool> {
    match payload {
        "ON" => Ok(true),
        "OFF" => Ok(false),
        _ => anyhow::bail!("invalid H7105 {name} payload {payload:?}"),
    }
}

fn parse_h7105_u8(payload: &str) -> anyhow::Result<u8> {
    Ok(parse_h7105_whole_number(payload)?.try_into()?)
}

fn parse_h7105_whole_number(payload: &str) -> anyhow::Result<u16> {
    let value: f32 = payload.parse()?;
    anyhow::ensure!(
        value.is_finite()
            && value >= 0.0
            && value <= u16::MAX as f32
            && value.fract().abs() < f32::EPSILON,
        "H7105 value must be a whole number"
    );
    Ok(value as u16)
}

fn parse_oscillation_speed(payload: &str) -> anyhow::Result<u8> {
    match payload {
        "Low" => Ok(1),
        "High" => Ok(3),
        _ => anyhow::bail!("invalid H7105 oscillation speed {payload:?}"),
    }
}

fn center_h7105_oscillation(config: &mut H7105OscillationConfig) {
    let half_span = (config.end_tenths - config.start_tenths) / 2;
    config.start_tenths = -half_span;
    config.end_tenths = half_span;
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn h7105_parses_home_assistant_number_payloads() {
        assert_eq!(parse_h7105_whole_number("25").unwrap(), 25);
        assert_eq!(parse_h7105_whole_number("25.0").unwrap(), 25);
        assert!(parse_h7105_whole_number("25.5").is_err());
    }

    #[test]
    fn h7129_speed_accepts_only_three_platform_gear_levels() {
        assert_eq!(h7129_speed_level(1).unwrap(), 1);
        assert_eq!(h7129_speed_level(2).unwrap(), 2);
        assert_eq!(h7129_speed_level(3).unwrap(), 3);
        assert!(h7129_speed_level(0).is_err());
        assert!(h7129_speed_level(4).is_err());
    }
}
