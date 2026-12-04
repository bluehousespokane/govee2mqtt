use crate::service::device::Device as ServiceDevice;
use crate::service::hass::topic_safe_id;
use crate::version_info::govee_version;
use serde::Serialize;

const MODEL: &str = "gv2mqtt";
const URL: &str = "https://github.com/wez/govee2mqtt";

#[derive(Serialize, Clone, Debug, Default)]
pub struct EntityConfig {
    pub availability_topic: String,
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_class: Option<&'static str>,
    pub origin: Origin,
    pub device: Device,
    pub unique_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entity_category: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
pub struct Origin {
    pub name: &'static str,
    pub sw_version: &'static str,
    pub url: &'static str,
}

impl Default for Origin {
    fn default() -> Self {
        Self {
            name: MODEL,
            sw_version: govee_version(),
            url: URL,
        }
    }
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct Device {
    pub name: String,
    pub manufacturer: String,
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sw_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggested_area: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub via_device: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub identifiers: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub connections: Vec<(String, String)>,
}

impl Device {
    pub fn for_device(device: &ServiceDevice) -> Self {
        let model = if device.lan_device.is_some() {
            format!("{} (LAN)", device.sku)
        } else if device.iot_api_supported() || device.http_device_info.is_some() {
            format!("{} (Cloud)", device.sku)
        } else {
            device.sku.clone()
        };

        Self {
            name: device.name(),
            manufacturer: "Govee".to_string(),
            model,
            model_id: Some(device.sku.clone()),
            sw_version: None,
            suggested_area: device.room_name().map(|s| s.to_string()),
            via_device: Some("gv2mqtt".to_string()),
            identifiers: vec![
                format!("gv2mqtt-{}", topic_safe_id(device)),
                /*
                device.computed_name(),
                device.id.to_string(),
                */
            ],
            connections: vec![],
        }
    }

    pub fn this_service() -> Self {
        Self {
            name: "Govee to MQTT".to_string(),
            manufacturer: "Wez Furlong".to_string(),
            model: "govee2mqtt".to_string(),
            model_id: None,
            sw_version: Some(govee_version().to_string()),
            suggested_area: None,
            via_device: None,
            identifiers: vec!["gv2mqtt".to_string()],
            connections: vec![],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Device as MqttDevice;
    use crate::lan_api::LanDevice;
    use crate::service::device::Device as ServiceDevice;
    use std::net::{IpAddr, Ipv4Addr};

    #[test]
    fn cloud_controlled_device_identifies_cloud_transport_and_keeps_raw_model_id() {
        let device = ServiceDevice::new("H7105", "fan-id");

        let metadata = MqttDevice::for_device(&device);

        assert_eq!(metadata.model, "H7105 (Cloud)");
        assert_eq!(metadata.model_id.as_deref(), Some("H7105"));
        assert_eq!(metadata.identifiers.len(), 1);
        assert_eq!(metadata.identifiers[0], "gv2mqtt-fan-id");
    }

    #[test]
    fn discovered_local_device_identifies_lan_transport() {
        let mut device = ServiceDevice::new("H60A1", "01:02:03:04:05:06");
        device.lan_device = Some(LanDevice {
            ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
            device: device.id.clone(),
            sku: device.sku.clone(),
            ble_version_hard: String::new(),
            ble_version_soft: String::new(),
            wifi_version_hard: String::new(),
            wifi_version_soft: String::new(),
        });

        let metadata = MqttDevice::for_device(&device);

        assert_eq!(metadata.model, "H60A1 (LAN)");
        assert_eq!(metadata.model_id.as_deref(), Some("H60A1"));
        assert_eq!(metadata.identifiers.len(), 1);
        assert_eq!(metadata.identifiers[0], "gv2mqtt-010203040506");
    }

    #[test]
    fn device_without_a_known_route_keeps_its_model_unlabelled() {
        let device = ServiceDevice::new("UNKNOWN", "device-id");

        let metadata = MqttDevice::for_device(&device);

        assert_eq!(metadata.model, "UNKNOWN");
        assert_eq!(metadata.model_id.as_deref(), Some("UNKNOWN"));
    }
}
