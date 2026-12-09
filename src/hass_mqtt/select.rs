use crate::hass_mqtt::base::{Device, EntityConfig, Origin};
use crate::hass_mqtt::instance::{publish_entity_config, EntityInstance};
use crate::hass_mqtt::work_mode::ParsedWorkMode;
use crate::service::device::Device as ServiceDevice;
use crate::service::hass::{availability_topic, topic_safe_id, HassClient, IdParameter};
use crate::service::state::StateHandle;
use anyhow::Context;
use mosquitto_rs::router::{Params, Payload, State};
use serde::Serialize;
use serde_json::json;

#[derive(Serialize, Clone, Debug)]
pub struct SelectConfig {
    #[serde(flatten)]
    pub base: EntityConfig,

    pub command_topic: String,
    pub options: Vec<String>,
    pub state_topic: String,
}

impl SelectConfig {
    pub async fn publish(&self, state: &StateHandle, client: &HassClient) -> anyhow::Result<()> {
        publish_entity_config("select", state, client, &self.base, self).await
    }
}

pub struct WorkModeSelect {
    select: SelectConfig,
    device_id: String,
    state: StateHandle,
}

impl WorkModeSelect {
    pub fn new(device: &ServiceDevice, work_modes: &ParsedWorkMode, state: &StateHandle) -> Self {
        let command_topic = format!("gv2mqtt/{id}/set-work-mode", id = topic_safe_id(device),);
        let state_topic = format!("gv2mqtt/{id}/notify-work-mode", id = topic_safe_id(device));
        let availability_topic = availability_topic();
        let unique_id = format!("gv2mqtt-{id}-workMode", id = topic_safe_id(device),);

        Self {
            select: SelectConfig {
                base: EntityConfig {
                    availability_topic,
                    name: Some("Mode".to_string()),
                    device_class: None,
                    origin: Origin::default(),
                    device: Device::for_device(device),
                    unique_id,
                    entity_category: None,
                    icon: None,
                },
                command_topic,
                state_topic,
                options: work_modes.get_mode_names(),
            },
            device_id: device.id.to_string(),
            state: state.clone(),
        }
    }
}

#[async_trait::async_trait]
impl EntityInstance for WorkModeSelect {
    async fn publish_config(&self, state: &StateHandle, client: &HassClient) -> anyhow::Result<()> {
        self.select.publish(state, client).await
    }

    async fn notify_state(&self, client: &HassClient) -> anyhow::Result<()> {
        let device = self
            .state
            .device_by_id(&self.device_id)
            .await
            .expect("device to exist");

        if let Some(mode_value) = device.humidifier_work_mode {
            if let Ok(work_mode) = ParsedWorkMode::with_device(&device) {
                let mode_value_json = json!(mode_value);
                if let Some(mode) = work_mode.mode_for_value(&mode_value_json) {
                    client
                        .publish(&self.select.state_topic, mode.name.to_string())
                        .await?;
                }
            }
        } else {
            let work_modes = ParsedWorkMode::with_device(&device)?;

            if let Some(cap) = device.get_state_capability_by_instance("workMode") {
                if let Some(mode_num) = cap.state.pointer("/value/workMode") {
                    if let Some(mode) = work_modes.mode_for_value(mode_num) {
                        return client
                            .publish(&self.select.state_topic, mode.name.to_string())
                            .await;
                    }
                }
            }
        }
        Ok(())
    }
}

pub struct SceneModeSelect {
    select: SelectConfig,
    device_id: String,
    state: StateHandle,
}

#[derive(Clone)]
pub struct H7129NightlightSceneSelect {
    select: SelectConfig,
    device_id: String,
    state: StateHandle,
}

impl H7129NightlightSceneSelect {
    pub fn new(device: &ServiceDevice, state: &StateHandle) -> anyhow::Result<Self> {
        let capability = device
            .get_capability_by_instance("nightlightScene")
            .ok_or_else(|| anyhow::anyhow!("H7129 nightlightScene capability is unavailable"))?;
        let options = match capability.parameters.as_ref() {
            Some(crate::platform_api::DeviceParameters::Enum { options }) => options,
            _ => anyhow::bail!("H7129 nightlightScene options are unavailable"),
        };
        let id = topic_safe_id(device);
        Ok(Self {
            select: SelectConfig {
                base: EntityConfig {
                    availability_topic: availability_topic(),
                    name: Some("Night Light Scene".to_string()),
                    device_class: None,
                    origin: Origin::default(),
                    device: Device::for_device(device),
                    unique_id: format!("gv2mqtt-{id}-nightlight-scene"),
                    entity_category: None,
                    icon: Some("mdi:lightbulb-night".to_string()),
                },
                command_topic: format!("gv2mqtt/h7129/{id}/nightlight-scene/command"),
                state_topic: format!("gv2mqtt/h7129/{id}/nightlight-scene/state"),
                options: options.iter().map(|option| option.name.clone()).collect(),
            },
            device_id: device.id.clone(),
            state: state.clone(),
        })
    }
}

#[async_trait::async_trait]
impl EntityInstance for H7129NightlightSceneSelect {
    async fn publish_config(&self, state: &StateHandle, client: &HassClient) -> anyhow::Result<()> {
        self.select.publish(state, client).await
    }

    async fn notify_state(&self, client: &HassClient) -> anyhow::Result<()> {
        let device = self
            .state
            .device_by_id(&self.device_id)
            .await
            .expect("device to exist");
        if let Some(value) = device
            .get_state_capability_by_instance("nightlightScene")
            .and_then(|cap| cap.state.pointer("/value"))
            .and_then(|value| value.as_i64())
        {
            if let Some(option) = device
                .get_capability_by_instance("nightlightScene")
                .and_then(|cap| cap.parameters.as_ref())
                .and_then(|parameters| match parameters {
                    crate::platform_api::DeviceParameters::Enum { options } => Some(options),
                    _ => None,
                })
                .and_then(|options| {
                    options
                        .iter()
                        .find(|option| option.value.as_i64() == Some(value))
                })
            {
                client
                    .publish(&self.select.state_topic, &option.name)
                    .await?;
            }
        }
        Ok(())
    }
}

pub async fn mqtt_h7129_nightlight_scene(
    Payload(scene): Payload<String>,
    Params(IdParameter { id }): Params<IdParameter>,
    State(state): State<StateHandle>,
) -> anyhow::Result<()> {
    let device = state.resolve_device_for_control(&id).await?;
    anyhow::ensure!(
        device.sku == "H7129",
        "H7129 scene route received {}",
        device.sku
    );
    let capability = device
        .get_capability_by_instance("nightlightScene")
        .ok_or_else(|| anyhow::anyhow!("H7129 nightlightScene capability is unavailable"))?;
    let value = capability
        .enum_parameter_by_name(&scene)
        .ok_or_else(|| anyhow::anyhow!("unknown H7129 nightlight scene {scene:?}"))?;
    state.device_control(&device, capability, value).await?;
    state.poll_iot_api(&device).await?;
    Ok(())
}

impl SceneModeSelect {
    pub async fn new(device: &ServiceDevice, state: &StateHandle) -> anyhow::Result<Option<Self>> {
        let Some(scenes) =
            optional_scenes(state.device_list_scenes(device).await, &device.to_string())
        else {
            return Ok(None);
        };

        let command_topic = format!("gv2mqtt/{id}/set-mode-scene", id = topic_safe_id(device));
        let state_topic = format!("gv2mqtt/{id}/notify-mode-scene", id = topic_safe_id(device));
        let availability_topic = availability_topic();
        let unique_id = format!("gv2mqtt-{id}-mode-scene", id = topic_safe_id(device));

        Ok(Some(Self {
            select: SelectConfig {
                base: EntityConfig {
                    availability_topic,
                    name: Some("Mode/Scene".to_string()),
                    device_class: None,
                    origin: Origin::default(),
                    device: Device::for_device(device),
                    unique_id,
                    entity_category: None,
                    icon: None,
                },
                command_topic,
                state_topic,
                options: scenes,
            },
            device_id: device.id.to_string(),
            state: state.clone(),
        }))
    }
}

fn optional_scenes(result: anyhow::Result<Vec<String>>, device: &str) -> Option<Vec<String>> {
    match result {
        Ok(scenes) if !scenes.is_empty() => Some(scenes),
        Ok(_) => None,
        Err(err) => {
            log::warn!("Unable to list optional scenes for {device}: {err:#}");
            None
        }
    }
}

#[cfg(test)]
mod scene_mode_select_tests {
    use super::*;

    #[test]
    fn omits_selector_when_scene_lookup_fails() {
        let scenes = optional_scenes(Err(anyhow::anyhow!("invalid scene response")), "DreamView");

        assert_eq!(scenes, None);
    }

    #[test]
    fn omits_selector_when_scene_list_is_empty() {
        let scenes = optional_scenes(Ok(Vec::new()), "DreamView");

        assert_eq!(scenes, None);
    }

    #[test]
    fn keeps_valid_scene_options() {
        let scenes = optional_scenes(
            Ok(vec!["Sunrise".to_string(), "Sunset".to_string()]),
            "Bedroom Light",
        );

        assert_eq!(
            scenes,
            Some(vec!["Sunrise".to_string(), "Sunset".to_string()])
        );
    }
}

#[async_trait::async_trait]
impl EntityInstance for SceneModeSelect {
    async fn publish_config(&self, state: &StateHandle, client: &HassClient) -> anyhow::Result<()> {
        self.select.publish(state, client).await
    }

    async fn notify_state(&self, client: &HassClient) -> anyhow::Result<()> {
        let device = self
            .state
            .device_by_id(&self.device_id)
            .await
            .expect("device to exist");

        if let Some(device_state) = device.device_state() {
            client
                .publish(
                    &self.select.state_topic,
                    device_state.scene.as_deref().unwrap_or(""),
                )
                .await?;
        }

        Ok(())
    }
}

pub async fn mqtt_set_mode_scene(
    Payload(scene): Payload<String>,
    Params(IdParameter { id }): Params<IdParameter>,
    State(state): State<StateHandle>,
) -> anyhow::Result<()> {
    let device = state.resolve_device_for_control(&id).await?;

    state
        .device_set_scene(&device, &scene)
        .await
        .context("mqtt_set_mode_scene: state.device_set_scene")?;

    Ok(())
}
