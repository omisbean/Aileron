//! All icons, as white pictures that get their color when they are drawn.

macro_rules! icons {
    ($($n:literal),*) => { [$(($n, include_bytes!(concat!("../assets/icons/", $n, ".png")).as_slice())),*] }
}

static ALL: [(&str, &[u8]); 41] = icons![
    "dash", "modes", "fan", "ssd", "keys", "gear", "moon", "wifi", "nowifi", "dim", "sun", "off", "mute", "voldn", "volup", "pad", "plane", "ins", "plus", "warn", "leaf", "laptop", "zap", "half",
    "house", "work", "coffee", "book", "code", "brush", "camera", "film", "music", "game", "rocket", "fire", "snow", "batt", "monitor", "star", "sliders"
];

/// The ones to choose from for a mode, and what they are called.
pub const FOR_MODES: [(&str, &str); 24] = [
    ("leaf", "Eco"), ("laptop", "Laptop"), ("zap", "Power"), ("sliders", "Custom"), ("house", "Home"), ("work", "Work"),
    ("coffee", "Coffee"), ("book", "Reading"), ("code", "Code"), ("brush", "Design"), ("camera", "Photos"), ("film", "Movies"),
    ("music", "Music"), ("game", "Games"), ("rocket", "Rocket"), ("fire", "Hot"), ("snow", "Cool"), ("moon", "Night"),
    ("sun", "Day"), ("half", "Balance"), ("plane", "Travel"), ("batt", "Battery"), ("monitor", "Monitor"), ("star", "Favorite"),
];

/// A white wing with a teal aileron. `assets/logo/make.py` draws it.
pub const LOGO: &[u8] = include_bytes!("../assets/logo/logo.png");

/// The name as the app itself knows it, and the picture. An unknown one becomes the warning sign.
pub fn find(name: &str) -> (&'static str, &'static [u8]) {
    *ALL.iter().find(|i| i.0 == name).unwrap_or_else(|| ALL.iter().find(|i| i.0 == "warn").expect("bundled icon"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_can_be_drawn() {
        for (n, png) in ALL {
            assert!(image::load_from_memory(png).is_ok(), "{n}");
        }
        for (n, _) in FOR_MODES {
            assert_eq!(find(n).0, n);
        }
    }
}
