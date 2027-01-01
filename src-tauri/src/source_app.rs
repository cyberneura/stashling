//! The app a copy came from, and the apps whose copies are not recorded (`ignored_apps`).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourceApp {
    /// Shown to the user; on macOS it depends on the system language.
    pub name: String,
    /// Bundle identifier on macOS, file name of the executable on Windows.
    pub id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IgnoredApp {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

impl IgnoredApp {
    /// An entry with an `id` goes by it alone. One typed by hand has only a `name`, which
    /// may also be the id.
    fn matches(&self, app: &SourceApp) -> bool {
        let same = |a: &str, b: &str| a.trim().to_lowercase() == b.trim().to_lowercase();
        let app_id = app.id.as_deref();
        match self.id.as_deref().filter(|id| !id.trim().is_empty()) {
            Some(id) => app_id.is_some_and(|a| same(id, a)),
            None => same(&self.name, &app.name) || app_id.is_some_and(|a| same(&self.name, a)),
        }
    }
}

pub fn is_ignored(ignored: &[IgnoredApp], app: Option<&SourceApp>) -> bool {
    app.is_some_and(|app| ignored.iter().any(|i| i.matches(app)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str, id: Option<&str>) -> SourceApp {
        SourceApp {
            name: name.into(),
            id: id.map(Into::into),
        }
    }

    fn entry(name: &str, id: Option<&str>) -> IgnoredApp {
        IgnoredApp {
            name: name.into(),
            id: id.map(Into::into),
        }
    }

    #[test]
    fn an_entry_with_an_id_goes_by_the_id_whatever_the_name() {
        // Arrange
        let ignored = [entry("Terminal", Some("com.apple.Terminal"))];
        // Act / Assert
        assert!(is_ignored(
            &ignored,
            Some(&app("ターミナル", Some("com.apple.terminal")))
        ));
        assert!(!is_ignored(
            &ignored,
            Some(&app("Terminal", Some("org.example.other")))
        ));
        assert!(!is_ignored(&ignored, Some(&app("Terminal", None))));
    }

    #[test]
    fn a_typed_entry_matches_the_name_or_the_id() {
        // Arrange
        let ignored = [entry("terminal ", None), entry("KeePass.exe", None)];
        // Act / Assert
        assert!(is_ignored(
            &ignored,
            Some(&app("Terminal", Some("com.apple.Terminal")))
        ));
        assert!(is_ignored(
            &ignored,
            Some(&app("KeePass", Some("keepass.exe")))
        ));
        assert!(!is_ignored(&ignored, Some(&app("Terminal 2", None))));
        assert!(!is_ignored(&ignored, None));
    }
}
