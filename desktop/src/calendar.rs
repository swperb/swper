// The person's calendar, read-only. Like PersonalData.calendar in app/main.swift: EventKit on a
// Mac, which asks the system permission once (the app's Info.plist must carry
// NSCalendarsFullAccessUsageDescription, or macOS stops the app when it asks). Windows uses
// Outlook when it is installed; otherwise (and on Linux) Google Calendar, through the same
// Google sign-in as Gmail.

use serde_json::Value;

const DENIED: &str = "swper isn't allowed to see the calendar. The person can allow it in System Settings → Privacy & Security → Calendars → swper.";

#[cfg(not(target_os = "macos"))]
pub fn events(from: &str, to: &str, query: &str) -> Result<Value, String> {
    let all = if crate::outlook::available() {
        crate::outlook::calendar(from, to)?
    } else if crate::PERSONAL.gmail.connected() {
        crate::PERSONAL.gmail.calendar(from, to)?
    } else {
        return Err(if cfg!(windows) {
            "swper reads the calendar in Outlook, or Google Calendar. Outlook isn't installed here, so the person can connect Google with the Connect Gmail button."
        } else {
            "swper reads Google Calendar on this system. The person can connect Google with the Connect Gmail button."
        }.into());
    };
    Ok(matching(all, query))
}

/// Events whose title, place, notes or calendar contain every word of the query.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn matching(all: Value, query: &str) -> Value {
    let ws = crate::personal::words(query);
    Value::Array(all.as_array().cloned().unwrap_or_default().into_iter().filter(|e| {
        let hay = ["title", "location", "notes", "calendar"].iter().map(|k| e[*k].as_str().unwrap_or("")).collect::<Vec<_>>().join(" ").to_lowercase();
        ws.iter().all(|w| hay.contains(w.as_str()))
    }).take(80).collect())
}

#[cfg(target_os = "macos")]
pub fn events(from: &str, to: &str, query: &str) -> Result<Value, String> {
    use block2::RcBlock;
    use objc2::runtime::Bool;
    use objc2_event_kit::{EKAuthorizationStatus, EKEntityType, EKEventStore};
    use objc2_foundation::{NSCalendar, NSCalendarUnit, NSCalendarOptions, NSDate, NSDateFormatter, NSError, NSLocale, NSString};
    use serde_json::json;
    use std::sync::mpsc;
    use std::time::Duration;

    unsafe {
        // Permission: asked once; the answer comes back on another thread.
        let status = EKEventStore::authorizationStatusForEntityType(EKEntityType::Event);
        // What macOS said, for "why can't it see my calendar?" (no event data).
        let _ = std::fs::write(crate::paths::log_dir().join("calendar.log"), format!("authorization status {}\n", status.0));
        if status == EKAuthorizationStatus::NotDetermined {
            let store = EKEventStore::new();
            let (tx, rx) = mpsc::channel::<bool>();
            let block = RcBlock::new(move |granted: Bool, _e: *mut NSError| { let _ = tx.send(granted.as_bool()); });
            store.requestFullAccessToEventsWithCompletion(RcBlock::as_ptr(&block));
            // The person may take a while to answer the system's question.
            if !rx.recv_timeout(Duration::from_secs(300)).unwrap_or(false) { return Err(DENIED.into()); }
        } else if status != EKAuthorizationStatus::FullAccess {
            return Err(DENIED.into());
        }
        let store = EKEventStore::new();

        // Days in the person's own time zone: from the start of `from` to the end of `to`.
        let day = NSDateFormatter::new();
        day.setDateFormat(Some(&NSString::from_str("yyyy-MM-dd")));
        day.setLocale(Some(&NSLocale::localeWithLocaleIdentifier(&NSString::from_str("en_US_POSIX"))));
        let cal = NSCalendar::currentCalendar();
        let today = cal.startOfDayForDate(&NSDate::now());
        let parse = |s: &str| day.dateFromString(&NSString::from_str(s)).map(|d| cal.startOfDayForDate(&d));
        let add_days = |d: &NSDate, n: isize| cal.dateByAddingUnit_value_toDate_options(NSCalendarUnit::Day, n, d, NSCalendarOptions::empty());
        let start = parse(from).unwrap_or(today);
        let mut end = parse(to).and_then(|d| add_days(&d, 1)).or_else(|| add_days(&start, 7)).ok_or("bad date")?;
        if end.timeIntervalSinceDate(&start) <= 0.0 { end = add_days(&start, 1).ok_or("bad date")?; }
        if end.timeIntervalSinceDate(&start) > 400.0 * 86400.0 { end = start.dateByAddingTimeInterval(400.0 * 86400.0); }

        let pred = store.predicateForEventsWithStartDate_endDate_calendars(&start, &end, None);
        let mut list: Vec<_> = store.eventsMatchingPredicate(&pred).to_vec();
        list.sort_by(|a, b| a.startDate().timeIntervalSince1970().partial_cmp(&b.startDate().timeIntervalSince1970()).unwrap_or(std::cmp::Ordering::Equal));

        let stamp = NSDateFormatter::new();
        stamp.setDateFormat(Some(&NSString::from_str("yyyy-MM-dd'T'HH:mm")));
        stamp.setLocale(Some(&NSLocale::localeWithLocaleIdentifier(&NSString::from_str("en_US_POSIX"))));
        let ws = crate::personal::words(query);
        let mut out = Vec::new();
        for e in list {
            let title = e.title().to_string();
            let location = e.location().map(|s| s.to_string()).unwrap_or_default();
            let notes = e.notes().map(|s| s.to_string()).unwrap_or_default();
            let calendar = e.calendar().map(|c| c.title().to_string()).unwrap_or_default();
            let hay = format!("{title} {location} {notes} {calendar}").to_lowercase();
            if !ws.iter().all(|w| hay.contains(w.as_str())) { continue; }
            out.push(json!({
                "title": if title.is_empty() { "(no title)".to_string() } else { title },
                "start": stamp.stringFromDate(&e.startDate()).to_string(), "end": stamp.stringFromDate(&e.endDate()).to_string(),
                "allDay": e.isAllDay(), "calendar": calendar, "location": location,
                "notes": notes.chars().take(300).collect::<String>(),
            }));
            if out.len() >= 80 { break; }
        }
        Ok(Value::Array(out))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn query_words_filter_events() {
        let all = serde_json::json!([{"title": "Dentist", "location": "Main St", "notes": "", "calendar": "Home"},
                                      {"title": "Standup", "location": "", "notes": "daily", "calendar": "Work"}]);
        let got = super::matching(all, "dentists home");
        assert_eq!(got.as_array().unwrap().len(), 1);
        assert_eq!(got[0]["title"], "Dentist");
    }
}
