pub fn normalize_title(input: &str) -> String {
    input.to_string()
}

#[cfg(test)]
mod tests {
    use super::normalize_title;

    #[test]
    fn trims_and_collapses_whitespace() {
        assert_eq!(normalize_title("  Loop   Lab \n"), "Loop Lab");
        assert_eq!(normalize_title("proof\t carrying   patch"), "proof carrying patch");
    }
}
