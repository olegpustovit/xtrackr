//! Memory-mapped city lookup.

use std::{net::IpAddr, path::Path};

use maxminddb::{MaxMindDbError, Mmap, Reader};
use serde::Deserialize;

use crate::capture::Inline;

pub struct Geo(Reader<Mmap>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub country: Option<[u8; 2]>,
    pub region: Option<Inline<48>>,
    pub city: Option<Inline<48>>,
}

#[derive(Deserialize)]
struct Country<'a> {
    iso_code: Option<&'a str>,
}

#[derive(Deserialize)]
struct Names<'a> {
    en: Option<&'a str>,
}

#[derive(Deserialize)]
struct Locality<'a> {
    #[serde(borrow)]
    names: Option<Names<'a>>,
}

impl Geo {
    /// # Safety
    /// Keep the mapped file immutable for this reader's lifetime. Replace databases by atomic rename.
    pub unsafe fn open(path: impl AsRef<Path>) -> Result<Self, MaxMindDbError> {
        // SAFETY: The caller guarantees the mapped file stays immutable.
        unsafe { Reader::open_mmap(path) }.map(Self)
    }

    pub fn lookup(&self, ip: IpAddr) -> Option<Place> {
        use maxminddb::PathElement::{Index, Key};
        let result = self.0.lookup(ip).ok()?;
        if !result.has_data() {
            return None;
        }
        let country = result
            .decode_path::<Country<'_>>(&[Key("country")])
            .ok()
            .flatten()
            .and_then(|country| country.iso_code)
            .and_then(|code| <[u8; 2]>::try_from(code.as_bytes()).ok())
            .filter(|code| code.iter().all(u8::is_ascii_uppercase));
        let locality = |path: &[maxminddb::PathElement<'_>]| {
            result
                .decode_path::<Locality<'_>>(path)
                .ok()
                .flatten()
                .and_then(|locality| locality.names?.en)
                .map(Inline::new)
        };
        Some(Place {
            country,
            region: locality(&[Key("subdivisions"), Index(0)]),
            city: locality(&[Key("city")]),
        })
    }
}
