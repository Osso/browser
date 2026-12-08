//! Color declarations shared by the native sidebar and the Settings preview.

use gpui_kit::{Rgba, rgba};
use std::borrow::Cow;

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
    let text = text.trim();
    let bare_hex =
        matches!(text.len(), 3 | 4 | 6 | 8) && text.bytes().all(|b| b.is_ascii_hexdigit());
    let literal = if bare_hex {
        Cow::Owned(format!("#{text}"))
    } else {
        Cow::Borrowed(text)
    };
    let color = literal
        .parse::<svgtypes::Color>()
        .map_err(|_| format!("Invalid color {text:?}."))?;
    Ok(rgba(u32::from_be_bytes([
        color.red,
        color.green,
        color.blue,
        color.alpha,
    ])))
}

#[cfg(test)]
mod tests {
    use super::{StyleVariables, parse_color};
    use gpui_kit::{rgb, rgba};

    #[test]
    fn read_applies_valid_declarations_and_ignores_an_invalid_set_whole() {
        let variables = StyleVariables::read("--frame-bg: navy; --active-el-fg: #fa03");
        assert_eq!(variables.frame_bg, Some(rgb(0x000080)));
        assert_eq!(variables.active_fg, Some(rgba(0xffaa0033)));
        let invalid = StyleVariables::read("--frame-bg: navy; --unknown: red");
        assert_eq!(invalid.frame_bg, None);
    }

    #[test]
    fn literal_colors_share_one_rgba_representation() {
        assert_eq!(parse_color("navy"), Ok(rgb(0x000080)));
        assert_eq!(parse_color("hsl(120, 100%, 50%)"), Ok(rgb(0x00ff00)));
        assert_eq!(parse_color("rgba(255, 0, 255, 0.5)"), Ok(rgba(0xff00ff80)));
        assert_eq!(parse_color("fa03"), Ok(rgba(0xffaa0033)));
        assert!(parse_color("#12zz").is_err());
        assert!(parse_color("red trailing").is_err());
    }

    #[test]
    fn declarations_apply_to_independent_surfaces_and_reset_to_defaults() {
        let style = StyleVariables::parse("--frame-bg: #2a4; --active-el-bg : #fa03;").unwrap();
        const FRAME: u32 = 0x22aa44;
        const ACTIVE: u32 = 0xffaa0033;
        assert_eq!(style.frame_bg, Some(rgb(FRAME)));
        assert_eq!(style.active_bg, Some(rgba(ACTIVE)));
        assert_eq!(style.toolbar_bg, None);
        assert_eq!(StyleVariables::parse("").unwrap().frame_bg, None);
        assert!(StyleVariables::parse(".tab { color: blue }").is_err());
    }

    #[test]
    fn each_sidebar_variable_sets_only_its_own_surface() {
        let style = StyleVariables::parse(
            "--frame-bg:#000001;--frame-fg:#000002;--toolbar-bg:#000003;\
             --toolbar-fg:#000004;--active-el-bg:#000005;--active-el-fg:#000006",
        )
        .unwrap();
        let colors = [
            style.frame_bg,
            style.frame_fg,
            style.toolbar_bg,
            style.toolbar_fg,
            style.active_bg,
            style.active_fg,
        ];
        assert_eq!(colors, [1, 2, 3, 4, 5, 6].map(|color| Some(rgb(color))));
    }
}
