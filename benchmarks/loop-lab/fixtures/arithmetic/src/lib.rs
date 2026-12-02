pub fn add_one(value: i32) -> i32 {
    value
}

#[cfg(test)]
mod tests {
    use super::add_one;

    #[test]
    fn adds_one() {
        assert_eq!(add_one(41), 42);
        assert_eq!(add_one(-1), 0);
    }
}
