/// Masks password managers, OS auth prompts, and user-excluded windows
/// at the perception layer before any text or image leaves the device.
pub struct SensitiveWindowMask {
    exclusions: Vec<String>,
}

impl Default for SensitiveWindowMask {
    fn default() -> Self {
        Self {
            exclusions: vec![
                "1password".into(),
                "bitwarden".into(),
                "keychain".into(),
                "keepass".into(),
                "lastpass".into(),
                "dashlane".into(),
                "proton pass".into(),
                "windows security".into(),
                "user account control".into(),
                "credential".into(),
                "sign in to apple".into(),
                "securityagent".into(),
            ],
        }
    }
}

impl SensitiveWindowMask {
    pub fn with_extra(mut self, extra: impl IntoIterator<Item = String>) -> Self {
        for item in extra {
            let clean = item.trim().to_ascii_lowercase();
            if !clean.is_empty() && !self.exclusions.contains(&clean) {
                self.exclusions.push(clean);
            }
        }
        self
    }

    pub fn is_sensitive(&self, app_name: &str, window_title: &str) -> bool {
        let app = app_name.to_ascii_lowercase();
        let title = window_title.to_ascii_lowercase();
        self.exclusions.iter().any(|ex| app.contains(ex) || title.contains(ex))
    }

    pub fn exclusions(&self) -> &[String] {
        &self.exclusions
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_password_managers_and_custom_apps() {
        let mask = SensitiveWindowMask::default().with_extra(["mybank".into()]);
        assert!(mask.is_sensitive("1Password 8", "Vault"));
        assert!(mask.is_sensitive("Firefox", "MyBank Login"));
        assert!(!mask.is_sensitive("VS Code", "main.rs"));
    }
}
