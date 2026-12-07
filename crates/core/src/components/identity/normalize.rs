#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(i16)]
pub enum IdentifierKind {
    Email = 1,
    Phone = 2,
}

/// Lower-case, trim, strip a "+alias" from the local part. None when it is not an email.
pub fn normalize_email(raw: &str) -> Option<String> {
    todo!("{raw}")
}

/// E.164: "+" and digits. A number without "+" or "00" gets `default_cc` (digits, e.g. "380").
/// None when it cannot be made into 8 to 15 digits.
pub fn normalize_phone(raw: &str, default_cc: Option<&str>) -> Option<String> {
    todo!("{raw} {default_cc:?}")
}
