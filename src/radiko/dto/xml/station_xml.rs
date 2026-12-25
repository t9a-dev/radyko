use serde::Deserialize;

use super::logo_xml::LogoXml;

#[derive(Debug, Deserialize, Clone)]
#[serde(rename = "stations")]
#[allow(dead_code)]
pub struct StationsXml {
    #[serde(rename = "@area_id")]
    pub area_id: String,
    #[serde(rename = "@area_name")]
    pub area_name: String,
    #[serde(rename = "station")]
    pub stations: Vec<StationXml>,
}

#[derive(Debug, Deserialize, Clone)]
#[allow(dead_code)]
pub struct StationXml {
    pub id: String,
    pub name: String,
    pub ascii_name: String,
    pub ruby: String,
    pub areafree: u8,
    pub timefree: u8,
    #[serde(rename = "logo")]
    pub logos: Vec<LogoXml>,
    pub banner: String,
    pub href: String,
    pub simul_max_delay: u32,
    pub tf_max_delay: u32,
}
