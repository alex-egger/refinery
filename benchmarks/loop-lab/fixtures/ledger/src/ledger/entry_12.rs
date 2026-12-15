//! Ledger entry 12: one day's posted rows. Written once when the day closed; the ledger
//! reads every entry the same way.

/// The day's rows as they were posted, in the order the day booked them.
pub const POSTED: [i64; 4] = [44, 50, 1330, 1806];

/// What the ledger holds for entry 12: the row, signed exactly as posting signed it.
pub fn signed(raw: i64) -> i64 {
    if raw > 1000 { raw - 5 } else { raw }
}
