use anyhow::{Context, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

pub const DEFAULT_CONFIG_STR: &str = include_str!("../default_config.toml");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SidebarPosition {
    Left,
    Right,
    Top,
    Bottom,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    pub geometry: Geometry,
    #[serde(default)]
    pub margins: Margins,
    #[serde(default)]
    pub interaction: Interaction,
    #[serde(default)]
    pub window_rule: Vec<WindowRule>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Geometry {
    pub width: i32,
    pub height: i32,
    pub gap: i32,
}

impl Default for Geometry {
    fn default() -> Self {
        Self {
            width: 400,
            height: 335,
            gap: 10,
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Margins {
    pub top: i32,
    pub right: i32,
    pub left: i32,
    pub bottom: i32,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Interaction {
    pub peek: i32,
    pub focus_peek: Option<i32>,
    pub position: SidebarPosition,
    pub sticky: bool,
}

impl Default for Interaction {
    fn default() -> Self {
        Self {
            peek: 10,
            focus_peek: None,
            position: SidebarPosition::Right,
            sticky: false,
        }
    }
}

impl Interaction {
    pub fn get_focus_peek(&self) -> i32 {
        self.focus_peek.unwrap_or(self.peek)
    }
}

#[derive(Debug, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct WindowRule {
    #[serde(default, with = "serde_regex")]
    pub app_id: Option<Regex>,
    #[serde(default, with = "serde_regex")]
    pub title: Option<Regex>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub peek: Option<i32>,
    pub focus_peek: Option<i32>,
    #[serde(default)]
    pub auto_add: bool,
}

impl Default for Config {
    fn default() -> Self {
        toml::from_str(DEFAULT_CONFIG_STR).expect("Default config file is invalid TOML")
    }
}

pub fn get_config_dir() -> Result<PathBuf> {
    let mut path = dirs::config_dir().context("Could not find config directory")?;
    path.push("niri-sidebar");
    Ok(path)
}

pub fn load_config() -> Config {
    let Ok(mut path) = get_config_dir() else {
        return Config::default();
    };
    path.push("config.toml");

    let content = match fs::read_to_string(&path) {
        Ok(content) => content,
        Err(e) => {
            if e.kind() != ErrorKind::NotFound {
                eprintln!("Error reading config.toml: {}. Using defaults.", e);
            }
            return Config::default();
        }
    };

    toml::from_str(&content).unwrap_or_else(|e| {
        eprintln!("Error parsing config.toml: {}. Using defaults.", e);
        Config::default()
    })
}

pub fn init_config() -> Result<()> {
    let mut path = get_config_dir()?;

    if !path.exists() {
        fs::create_dir_all(&path)?;
        println!("Created directory: {:?}", path);
    }

    path.push("config.toml");

    if path.exists() {
        anyhow::bail!("Config file already exists at {:?}", path);
    }

    fs::write(&path, DEFAULT_CONFIG_STR)?;
    println!("Default config written to {:?}", path);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_missing_sections_and_fields_use_defaults() {
        let config: Config = toml::from_str("[interaction]\nsticky = true").unwrap();

        assert!(config.interaction.sticky);
        assert_eq!(config.interaction.peek, 10);
        assert_eq!(config.geometry.width, 400);
        assert_eq!(config.margins.top, 0);
    }

    #[test]
    fn test_fallback_values_match_default_config_file() {
        let from_file = Config::default();
        let geometry = Geometry::default();
        let interaction = Interaction::default();

        assert_eq!(from_file.geometry.width, geometry.width);
        assert_eq!(from_file.geometry.height, geometry.height);
        assert_eq!(from_file.geometry.gap, geometry.gap);
        assert_eq!(from_file.interaction.peek, interaction.peek);
        assert_eq!(from_file.interaction.position, interaction.position);
        assert_eq!(from_file.interaction.sticky, interaction.sticky);
    }

    #[test]
    fn test_unknown_settings_are_rejected() {
        let error = toml::from_str::<Config>("[interaction]\nstikcy = true").unwrap_err();

        assert!(error.message().contains("stikcy"));
    }
}
