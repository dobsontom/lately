//! Words for dates.

use jiff::civil::Date;

/// A heading for a day, counted back from today within the last week.
pub fn day(day: Date, today: Date) -> String {
    match (today - day).get_days() {
        0 => "today".into(),
        1 => "yesterday".into(),
        days @ 2..7 => format!("{days} days ago"),
        _ if day.year() == today.year() => day.strftime("%a %-d %b").to_string(),
        _ => day.strftime("%-d %b %Y").to_string(),
    }
}
