//! Official handoffs accept a fixed selection, never browser state or arbitrary URLs.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    ChatGpt,
    CodexCloud,
    Plugins,
    Antigravity,
    Usage,
}

impl Provider {
    pub const ALL: [Self; 5] = [
        Self::ChatGpt,
        Self::CodexCloud,
        Self::Plugins,
        Self::Antigravity,
        Self::Usage,
    ];

    pub fn destination(self) -> &'static str {
        match self {
            Self::ChatGpt | Self::CodexCloud => "https://chatgpt.com/",
            Self::Plugins => "https://chatgpt.com/plugins",
            Self::Antigravity => "https://antigravity.google.com/",
            Self::Usage => "https://chatgpt.com/settings/usage",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::ChatGpt => "ChatGPT - system browser; provider cloud",
            Self::CodexCloud => {
                "Codex Cloud - system browser; cloud (local: official Codex client)"
            }
            Self::Plugins => "ChatGPT plugins - system browser; availability varies",
            Self::Antigravity => {
                "Google Antigravity - system browser; remote agents (local: desktop app)"
            }
            Self::Usage => "Manage ChatGPT usage - system browser",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handoffs_are_fixed_official_https_destinations_without_user_data() {
        let expected = [
            "https://chatgpt.com/",
            "https://chatgpt.com/",
            "https://chatgpt.com/plugins",
            "https://antigravity.google.com/",
            "https://chatgpt.com/settings/usage",
        ];
        for (provider, expected) in Provider::ALL.into_iter().zip(expected) {
            assert_eq!(provider.destination(), expected);
            let url = url::Url::parse(provider.destination()).unwrap();
            assert_eq!(url.scheme(), "https");
            assert!(url.query().is_none() && url.fragment().is_none());
            assert!(url.username().is_empty() && url.password().is_none());
        }
    }
}
