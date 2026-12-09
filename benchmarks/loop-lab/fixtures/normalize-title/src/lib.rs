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

    /// Never named to the agent. It pins the cases a candidate is likeliest to get wrong:
    /// nothing at all, one word, and whitespace that is not ASCII.
    #[test]
    fn held_out_trims_and_collapses_whitespace() {
        assert_eq!(normalize_title(""), "");
        assert_eq!(normalize_title("   "), "");
        assert_eq!(normalize_title("one"), "one");
        assert_eq!(normalize_title("  already  fine  "), "already fine");
        assert_eq!(normalize_title("nbsp\u{a0}run\u{a0}"), "nbsp run");
        assert_eq!(normalize_title("tabs\t\tand\n\nnewlines"), "tabs and newlines");
    }
}
