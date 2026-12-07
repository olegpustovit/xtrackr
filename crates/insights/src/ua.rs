//! Compact request user-agent classification.

macro_rules! codes {
    ($name:ident { $($variant:ident = $code:literal => $label:literal),+ $(,)? }) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        #[repr(i16)]
        pub enum $name { $($variant = $code),+ }

        impl $name {
            pub const fn code(self) -> i16 { self as i16 }

            pub const fn from_code(code: i16) -> Option<Self> {
                match code { $($code => Some(Self::$variant),)+ _ => None }
            }

            pub const fn label(self) -> &'static str {
                match self { $(Self::$variant => $label),+ }
            }
        }
    };
}

codes!(Os {
    Other = 0 => "Other", Windows = 1 => "Windows", MacOs = 2 => "macOS",
    Ios = 3 => "iOS", Android = 4 => "Android", Linux = 5 => "Linux", ChromeOs = 6 => "ChromeOS",
});
codes!(Device { Desktop = 0 => "Desktop", Mobile = 1 => "Mobile", Tablet = 2 => "Tablet", Bot = 3 => "Bot" });
codes!(Browser {
    Other = 0 => "Other", Chrome = 1 => "Chrome", Safari = 2 => "Safari", Firefox = 3 => "Firefox",
    Edge = 4 => "Edge", Opera = 5 => "Opera", SamsungInternet = 6 => "Samsung Internet", InApp = 7 => "In-app",
});

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ua {
    pub os: Os,
    pub device: Device,
    pub browser: Browser,
    pub browser_major: Option<i16>,
}

pub fn parse(ua: &str) -> Ua {
    let has = |token| ua.contains(token);
    let ipad = has("iPad") || (has("Macintosh") && has("Mobile/"));
    let android = has("Android");
    let os = if ipad || has("iPhone") || has("iPod") {
        Os::Ios
    } else if has("Windows") {
        Os::Windows
    } else if android {
        Os::Android
    } else if has("CrOS") {
        Os::ChromeOs
    } else if has("Mac OS X") || has("Macintosh") {
        Os::MacOs
    } else if has("Linux") || has("X11") {
        Os::Linux
    } else {
        Os::Other
    };
    let bot = ua.as_bytes().iter().enumerate().any(|(i, byte)| {
        let tokens: &[&[u8]] = match byte.to_ascii_lowercase() {
            b'b' => &[b"bot"],
            b'c' => &[b"crawler", b"curl/"],
            b's' => &[b"spider", b"slurp"],
            b'f' => &[b"facebookexternalhit", b"feedfetcher"],
            b'p' => &[b"python-requests"],
            b'w' => &[b"wget/"],
            b'h' => &[b"headlesschrome"],
            _ => return false,
        };
        tokens.iter().any(|token| {
            ua.as_bytes()
                .get(i..i + token.len())
                .is_some_and(|part| part.eq_ignore_ascii_case(token))
        })
    });
    let device = if bot {
        Device::Bot
    } else if ipad || has("Tablet") || (android && !has("Mobile")) {
        Device::Tablet
    } else if has("Mobile") || has("iPhone") || has("iPod") {
        Device::Mobile
    } else {
        Device::Desktop
    };
    let in_app = has("; wv")
        || has("FBAN/")
        || has("FBAV/")
        || has("Instagram")
        || has("MicroMessenger/")
        || has("Line/")
        || (os == Os::Ios
            && has("AppleWebKit/")
            && !has("Safari/")
            && !has("CriOS/")
            && !has("FxiOS/")
            && !has("EdgiOS/"));
    let (browser, browser_major) = if in_app {
        (Browser::InApp, None)
    } else {
        [
            ("Edg/", Browser::Edge),
            ("EdgA/", Browser::Edge),
            ("EdgiOS/", Browser::Edge),
            ("Edge/", Browser::Edge),
            ("OPR/", Browser::Opera),
            ("OPiOS/", Browser::Opera),
            ("SamsungBrowser/", Browser::SamsungInternet),
            ("Firefox/", Browser::Firefox),
            ("FxiOS/", Browser::Firefox),
            ("Chrome/", Browser::Chrome),
            ("CriOS/", Browser::Chrome),
            ("Version/", Browser::Safari),
        ]
        .into_iter()
        .find_map(|(token, browser)| {
            if browser == Browser::Safari && !has("Safari/") {
                return None;
            }
            let (_, rest) = ua.split_once(token)?;
            let end = rest.bytes().take_while(u8::is_ascii_digit).count();
            Some((browser, rest[..end].parse().ok()))
        })
        .unwrap_or(if has("Safari/") {
            (Browser::Safari, None)
        } else {
            (Browser::Other, None)
        })
    };
    Ua {
        os,
        device,
        browser,
        browser_major,
    }
}
