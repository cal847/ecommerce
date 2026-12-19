/// Returns the 2547XXXXXXXX / 2541XXXXXXXX form, or None if it isn't a valid Kenyan mobile number.
pub fn normalize(raw: &str) -> Option<String> {
    let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
    let n = match digits.len() {
        10 if digits.starts_with('0') => format!("254{}", &digits[1..]),
        9 if digits.starts_with('7') || digits.starts_with('1') => format!("254{digits}"),
        12 if digits.starts_with("254") => digits,
        _ => return None,
    };
    (n.starts_with("2547") || n.starts_with("2541")).then_some(n)
}

/// 254712345678 -> 25471***78. For logs only.
pub fn mask(p: &str) -> String {
    let c: Vec<char> = p.chars().collect();
    if c.len() < 8 {
        return "***".into();
    }
    format!(
        "{}***{}",
        c[..5].iter().collect::<String>(),
        c[c.len() - 2..].iter().collect::<String>()
    )
}

#[cfg(test)]
mod tests {
    use super::normalize;

    #[test]
    fn accepts_common_formats() {
        for raw in ["0712345678", "+254712345678", "254712345678", "712 345 678"] {
            assert_eq!(normalize(raw).as_deref(), Some("254712345678"), "{raw}");
        }
    }

    #[test]
    fn rejects_garbage() {
        assert_eq!(normalize("12345"), None);
        assert_eq!(normalize("0212345678"), None);
    }
}
