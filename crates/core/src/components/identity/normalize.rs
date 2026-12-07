#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(i16)]
pub enum IdentifierKind {
    Email = 1,
    Phone = 2,
}

/// Lower-case, trim, strip a "+alias" from the local part. None when it is not an email.
pub fn normalize_email(raw: &str) -> Option<String> {
    let (local, domain) = raw.trim().split_once('@')?;
    if local.chars().any(|c| c.is_whitespace() || c.is_control())
        || !domain.contains('.')
        || !domain.split('.').all(|label| {
            !label.is_empty()
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.chars().all(|c| c.is_alphanumeric() || c == '-')
        })
    {
        return None;
    }
    let local = local.split('+').next()?;
    if local.split('.').any(str::is_empty)
        || local.chars().any(|c| {
            c.is_ascii() && !c.is_ascii_alphanumeric() && !".!#$%&'*/=?^_`{|}~-".contains(c)
        })
    {
        return None;
    }
    Some(format!("{local}@{domain}").to_lowercase())
}

/// E.164: "+" and digits. A number without "+" or "00" gets `default_cc` (digits, e.g. "380").
/// None when it cannot be made into 8 to 15 digits.
pub fn normalize_phone(raw: &str, default_cc: Option<&str>) -> Option<String> {
    let raw = raw.trim();
    let mut result = String::with_capacity(16);
    result.push('+');
    let number = if let Some(number) = raw.strip_prefix('+').or_else(|| raw.strip_prefix("00")) {
        number
    } else {
        let cc = default_cc?;
        if cc.is_empty() || !cc.bytes().all(|c| c.is_ascii_digit()) || cc.len() > 3 {
            return None;
        }
        result.push_str(cc);
        raw
    };
    let mut has_number = false;
    for c in number.chars() {
        match c {
            '0'..='9' if result.len() < 16 => {
                result.push(c);
                has_number = true;
            }
            '(' | ')' | '-' | '.' => {}
            c if c.is_whitespace() => {}
            _ => return None,
        }
    }
    (has_number && result.len() >= 9 && !result.starts_with("+0")).then_some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn email() {
        assert_eq!(
            normalize_email("  Ada.L+shop@EXAMPLE.Com ").as_deref(),
            Some("ada.l@example.com")
        );
        for invalid in [
            "no-at",
            "@example.com",
            "+tag@example.com",
            "a@b@c.com",
            "a b@example.com",
            "a@example..com",
            "a@localhost",
        ] {
            assert_eq!(normalize_email(invalid), None);
        }
    }

    #[test]
    fn phone() {
        for input in ["+1 (202) 555-0123", "0012025550123", "202.555.0123"] {
            assert_eq!(
                normalize_phone(input, Some("1")).as_deref(),
                Some("+12025550123")
            );
        }
        assert_eq!(normalize_phone("2025550123", None), None);
        for invalid in [
            "+012345678",
            "+1234567",
            "+1234567890123456",
            "+12025550123 ext 4",
            "++12025550123",
        ] {
            assert_eq!(normalize_phone(invalid, Some("1")), None);
        }
    }
}
