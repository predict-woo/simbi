use serde::{Deserialize, Serialize};

/// The colors of the whole app. Each theme has a light and a dark look.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ColorTheme {
    Pine,
    Lagoon,
    Ocean,
    Iris,
    Rose,
    Sepia,
    Graphite,
    /// The green of the app's icon. Also stands in for a theme this version doesn't know.
    #[default]
    #[serde(other)]
    Moss,
}

impl ColorTheme {
    /// In the order Settings shows them.
    pub const ALL: [Self; 8] =
        [Self::Moss, Self::Pine, Self::Lagoon, Self::Ocean, Self::Iris, Self::Rose, Self::Sepia, Self::Graphite];

    /// What Settings calls it.
    pub fn title(self) -> &'static str {
        match self {
            Self::Moss => "Moss",
            Self::Pine => "Pine",
            Self::Lagoon => "Lagoon",
            Self::Ocean => "Ocean",
            Self::Iris => "Iris",
            Self::Rose => "Rose",
            Self::Sepia => "Sepia",
            Self::Graphite => "Graphite",
        }
    }
}
