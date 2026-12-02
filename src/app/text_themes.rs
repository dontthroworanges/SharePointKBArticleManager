//! Settings › Theme Manager: choosing, making, renaming, deleting, importing and exporting text
//! themes, and changing the styles of the one in use (see `crate::themes`). What changes is
//! saved by `remember_choices`, and reaches the page with the other view settings.

use super::*;
use crate::themes::{self, Library, Theme};

impl Editor {
    /// The fonts to choose from for a style: those installed, and the style's own if it is not
    /// (as from a theme made on another computer), marked so. With the index of the style's.
    pub(super) fn font_choices(&self, font: &str) -> (Vec<String>, Option<usize>) {
        let mut fonts: Vec<String> = crate::fonts::installed().to_vec();
        let index = match fonts.iter().position(|f| f.eq_ignore_ascii_case(font)) {
            Some(index) => index,
            None => {
                fonts.insert(0, format!("{font} (not installed)"));
                0
            }
        };
        (fonts, Some(index))
    }

    /// The themes as saved, perhaps by another window since this one read them.
    pub(super) fn reload_text_themes(&mut self) {
        let themes = Library::load(None);
        *self.themes_saved.borrow_mut() = themes.clone();
        self.themes = themes;
        self.theme_name = self.themes.active().name;
    }

    fn use_text_theme(&mut self, name: String) {
        self.themes.active = name;
        self.theme_name = self.themes.active().name;
    }

    pub(super) fn choose_text_theme(&mut self, index: Option<usize>) {
        if let Some(theme) = index.and_then(|index| self.themes.all().into_iter().nth(index)) {
            self.use_text_theme(theme.name);
        }
    }

    /// A copy of the theme in use, to change.
    pub(super) fn new_text_theme(&mut self) {
        let mut theme = self.themes.active();
        theme.name = if theme.is_built_in() {
            "My theme".into()
        } else {
            format!("{} copy", theme.name)
        };
        self.themes.add(theme);
        self.theme_name = self.themes.active().name;
    }

    /// The name typed for the theme in use. It is used once it is one no other theme has.
    pub(super) fn rename_text_theme(&mut self, name: String) {
        if self.themes.active().is_built_in() {
            return;
        }
        self.themes.rename_active(&name);
        self.theme_name = name;
    }

    /// Why the name typed cannot be used, if it cannot.
    pub(super) fn theme_name_problem(&self) -> Option<&'static str> {
        let name = themes::clean_name(&self.theme_name);
        let active = self.themes.active();
        if active.is_built_in() || name == active.name {
            None
        } else if name.is_empty() {
            Some("A theme needs a name.")
        } else {
            Some("Another theme has this name.")
        }
    }

    pub(super) fn ask_to_delete_text_theme(&mut self) {
        let theme = self.themes.active();
        if !theme.is_built_in() && self.dialog.is_none() {
            self.dialog = Some(Dialog {
                kind: DialogKind::DeleteTheme(theme.name),
                fields: Vec::new(),
            });
        }
    }

    /// Deletes the theme of this name, if it is still the one in use.
    pub(super) fn delete_text_theme(&mut self, name: &str) {
        if self.themes.active == name {
            self.themes.remove_active();
            self.theme_name = self.themes.active().name;
            self.theme_style_open = None;
        }
    }

    pub(super) fn import_text_theme(&mut self) {
        let Some(path) = file_dialog()
            .set_title("Import theme")
            .add_filter("Theme", &["json"])
            .pick_file()
        else {
            return;
        };
        match themes::read_file(&path) {
            Ok(theme) => {
                // An imported copy of the built-in theme is a theme of the user's.
                self.themes.add(theme);
                self.theme_name = self.themes.active().name;
                self.theme_style_open = None;
                self.status = format!("Imported the theme {}", self.theme_name);
            }
            Err(error) => self.report(format!(
                "{} could not be imported. {error}",
                file_name(&path)
            )),
        }
    }

    pub(super) fn export_text_theme(&mut self) {
        let theme = self.themes.active();
        let Some(mut path) = file_dialog()
            .set_title("Export theme")
            .set_file_name(format!("{}.json", file_safe(&theme.name)))
            .add_filter("Theme", &["json"])
            .save_file()
        else {
            return;
        };
        if path.extension().is_none() {
            path.set_extension("json");
        }
        match themes::write_file(&theme, &path) {
            Ok(()) => self.status = format!("Exported the theme to {}", file_name(&path)),
            Err(error) => self.report(format!(
                "The theme could not be exported to {}. {error}",
                file_name(&path)
            )),
        }
    }

    /// Changes a style of the user's theme in use. (The built-in theme's controls are off.)
    fn change_style(&mut self, index: usize, change: impl FnOnce(&mut themes::TextStyle)) {
        if let Some(style) = self
            .themes
            .active_mut()
            .and_then(|theme| theme.styles.get_mut(index))
        {
            change(style);
        }
    }

    pub(super) fn set_theme_font(&mut self, index: usize, choice: Option<usize>) {
        let Some(current) = self
            .themes
            .active()
            .styles
            .get(index)
            .map(|s| s.font.clone())
        else {
            return;
        };
        let (fonts, _) = self.font_choices(&current);
        // The first choice may be the style's own font, which is not installed: no change.
        let Some(font) = choice
            .and_then(|choice| fonts.get(choice))
            .filter(|font| crate::fonts::is_installed(font))
        else {
            return;
        };
        let font = themes::clean_font(font);
        self.change_style(index, |style| style.font = font);
    }

    pub(super) fn set_theme_weight(&mut self, index: usize, choice: Option<usize>) {
        if let Some(&(weight, _)) = choice.and_then(|choice| themes::WEIGHTS.get(choice)) {
            self.change_style(index, |style| style.weight = weight);
        }
    }

    pub(super) fn set_theme_size(&mut self, index: usize, size: Option<f64>) {
        // An empty or unreadable box changes nothing.
        if let Some(size) = size.filter(|size| size.is_finite()) {
            let size = themes::round_size(size as f32);
            self.change_style(index, |style| style.size = size);
        }
    }

    pub(super) fn set_theme_color(&mut self, index: usize, color: Color) {
        self.change_style(index, |style| style.color = [color.r, color.g, color.b]);
    }

    pub(super) fn reset_theme_style(&mut self, index: usize) {
        if let Some(sharepoint) = Theme::sharepoint().styles.get(index).cloned() {
            self.change_style(index, |style| *style = sharepoint);
        }
    }
}

/// A theme's name as a file name: without the characters Windows does not allow in one.
fn file_safe(name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|c| if "<>:\"/\\|?*".contains(c) { '-' } else { c })
        .collect();
    let safe = safe.trim().trim_end_matches('.').to_string();
    if safe.is_empty() {
        "Theme".into()
    } else {
        safe
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn theme_names_become_file_names() {
        assert_eq!(super::file_safe("Contoso: Blue/Gray"), "Contoso- Blue-Gray");
        assert_eq!(super::file_safe(" ... "), "Theme");
    }
}
