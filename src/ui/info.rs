pub struct Entry {
    pub name: &'static str,
    pub text: &'static str,
    pub action: &'static str,
    pub url: &'static str,
}

pub const PROJECT: [Entry; 3] = [
    Entry {
        name: "Biobuch",
        text: "Creator of Rewind",
        action: "",
        url: "",
    },
    Entry {
        name: "GitHub",
        text: "github.com/biobuch/rewind",
        action: "Open GitHub",
        url: "https://github.com/biobuch/rewind",
    },
    Entry {
        name: "Discord",
        text: "discord.gg/HfXe7dwFXV",
        action: "Join Discord",
        url: "https://discord.gg/HfXe7dwFXV",
    },
];

pub const CREDITS: [Entry; 5] = [
    Entry {
        name: "Louss",
        text: "Created the new UI, the refreshed UI design and the website",
        action: "Open Instagram",
        url: "https://www.instagram.com/louss.work",
    },
    Entry {
        name: "redivonaut",
        text: "Special thank you for their contribution",
        action: "Open GitHub",
        url: "https://github.com/redivonaut",
    },
    Entry {
        name: "Ash",
        text: "Egyptian Arabic translation",
        action: "Open GitHub",
        url: "https://github.com/pyes6855",
    },
    Entry {
        name: "mousEHEHE",
        text: "Russian translation",
        action: "Open GitHub",
        url: "https://github.com/mousEHEHE",
    },
    Entry {
        name: "Giuliano",
        text: "French translation",
        action: "Open GitHub",
        url: "https://github.com/giupyyy",
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::SettingsCategory;

    #[test]
    fn info_is_the_last_settings_page_everywhere() {
        assert_eq!(SettingsCategory::ALL.last(), Some(&SettingsCategory::Info));
        assert_eq!(crate::ui::v1::last_settings_page(), SettingsCategory::Info);
    }

    #[test]
    fn names_and_links_are_the_ones_the_creator_gave() {
        let links: Vec<_> = PROJECT.iter().chain(&CREDITS).map(|e| (e.name, e.url)).collect();
        assert_eq!(
            links,
            [
                ("Biobuch", ""),
                ("GitHub", "https://github.com/biobuch/rewind"),
                ("Discord", "https://discord.gg/HfXe7dwFXV"),
                ("Louss", "https://www.instagram.com/louss.work"),
                ("redivonaut", "https://github.com/redivonaut"),
                ("Ash", "https://github.com/pyes6855"),
                ("mousEHEHE", "https://github.com/mousEHEHE"),
                ("Giuliano", "https://github.com/giupyyy"),
            ]
        );
    }
}
