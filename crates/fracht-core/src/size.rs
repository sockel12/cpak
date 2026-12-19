/// A number of bytes as people read it, in binary units: `512 B`, `1.5 KiB`, `3.2 GiB`.
pub fn readable(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KiB", "MiB", "GiB", "TiB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    // Precision beyond one decimal is not shown, so the rounding of the conversion does not matter.
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_are_shown_in_the_largest_unit_that_fits() {
        assert_eq!(readable(0), "0 B");
        assert_eq!(readable(1023), "1023 B");
        assert_eq!(readable(1024), "1.0 KiB");
        assert_eq!(readable(1536), "1.5 KiB");
        assert_eq!(readable(5 * 1024 * 1024 + 300 * 1024), "5.3 MiB");
        assert_eq!(readable(3 * 1024 * 1024 * 1024), "3.0 GiB");
        assert_eq!(readable(u64::MAX), "16777216.0 TiB");
    }
}
