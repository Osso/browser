//! Color declarations shared by the native sidebar and the Settings preview.

use gpui_kit::{Rgba, rgb, rgba};

const CHANNELS: [usize; 2] = [3, 4];

#[derive(Default)]
pub(in crate::browser) struct StyleVariables {
    pub frame_bg: Option<Rgba>,
    pub frame_fg: Option<Rgba>,
    pub toolbar_bg: Option<Rgba>,
    pub toolbar_fg: Option<Rgba>,
    pub active_bg: Option<Rgba>,
    pub active_fg: Option<Rgba>,
}

impl StyleVariables {
    pub fn read(text: &str) -> Self {
        match Self::parse(text) {
            Ok(variables) => variables,
            Err(error) => {
                log::warn!("ignore invalid sidebar style variables: {error}");
                Self::default()
            }
        }
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let mut variables = Self::default();
        for declaration in text
            .split(';')
            .map(str::trim)
            .filter(|text| !text.is_empty())
        {
            let (name, value) = declaration
                .split_once(':')
                .ok_or_else(|| format!("Expected a name and color in {declaration:?}."))?;
            let slot = variables.color_slot(name.trim())?;
            *slot = Some(parse_color(value.trim())?);
        }
        Ok(variables)
    }

    fn color_slot(&mut self, name: &str) -> Result<&mut Option<Rgba>, String> {
        match name {
            "--frame-bg" => Ok(&mut self.frame_bg),
            "--frame-fg" => Ok(&mut self.frame_fg),
            "--toolbar-bg" => Ok(&mut self.toolbar_bg),
            "--toolbar-fg" => Ok(&mut self.toolbar_fg),
            "--active-el-bg" => Ok(&mut self.active_bg),
            "--active-el-fg" => Ok(&mut self.active_fg),
            _ => Err(format!("Unknown sidebar color variable {name:?}.")),
        }
    }
}

pub(in crate::browser) fn parse_color(text: &str) -> Result<Rgba, String> {
    let hex = text.strip_prefix('#').unwrap_or(text);
    let expanded;
    let hex = if CHANNELS.contains(&hex.len()) {
        expanded = hex
            .chars()
            .flat_map(|digit| [digit, digit])
            .collect::<String>();
        expanded.as_str()
    } else {
        hex
    };
    let parsed = u32::from_str_radix(hex, 16).map_err(|_| format!("Invalid color {text:?}."))?;
    match hex.len() {
        6 => Ok(rgb(parsed)),
        8 => Ok(rgba(parsed)),
        _ => Err(format!("Expected a hex color, got {text:?}.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declarations_apply_to_independent_surfaces_and_reset_to_defaults() {
        let style = StyleVariables::parse("--frame-bg: #2a4; --active-el-bg: #fa03;").unwrap();
        const FRAME: u32 = 0x22aa44;
        const ACTIVE: u32 = 0xffaa0033;
        assert_eq!(style.frame_bg, Some(rgb(FRAME)));
        assert_eq!(style.active_bg, Some(rgba(ACTIVE)));
        assert_eq!(style.toolbar_bg, None);
        assert_eq!(StyleVariables::parse("").unwrap().frame_bg, None);
        assert!(StyleVariables::parse(".tab { color: blue }").is_err());
    }
}
