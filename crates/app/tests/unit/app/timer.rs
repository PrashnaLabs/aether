use super::*;
use chrono::Utc;

/// Friday 2026-01-02 at `h:m` UTC.
fn friday(h: u32, m: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 1, 2, h, m, 0).unwrap()
}

#[test]
fn commands_read_as_a_schedule_and_a_prompt() {
    assert_eq!(timer_rest("/timer"), Some(""));
    assert_eq!(timer_rest("/timers x"), None);
    assert_eq!(
        parse_timer("every 2h check CI\nand fix it"),
        Ok((When::Every(120), "every 2h".into(), "check CI\nand fix it".into()))
    );
    assert!(parse_timer("daily 9:05 go").is_ok());
    for bad in
        ["", "every", "every 30m", "every 1m go", "every xm go", "daily 25:00 go", "soon 1h go"]
    {
        assert!(parse_timer(bad).is_err(), "{bad}");
    }
    assert!(parse_timer("every 9223372036854775807d go").is_err());
}

#[test]
fn next_times_skip_past_ones_and_weekends() {
    let next = |when: &str, now| When::parse(when).unwrap().next(&now).unwrap();
    assert_eq!(next("every 30m", friday(9, 0)), friday(9, 30));
    assert_eq!(next("daily 09:00", friday(8, 0)), friday(9, 0));
    assert_eq!(next("daily 09:00", friday(9, 0)), friday(9, 0) + Duration::days(1));
    assert_eq!(next("weekdays 09:00", friday(10, 0)), friday(9, 0) + Duration::days(3));
}

#[test]
fn missed_runs_fire_once_and_spent_timers_go() {
    let timer = |when: &str, at: DateTime<Utc>| PromptTimer {
        chat: 1,
        when: when.into(),
        prompt: when.into(),
        next_ms: at.timestamp_millis(),
    };
    let now = friday(12, 0);
    let mut timers = vec![
        timer("every 30m", now - Duration::days(4)),
        timer("at 11:00", friday(11, 0)),
        timer("daily 13:00", friday(13, 0)),
    ];
    let due = take_due(&mut timers, &now);
    assert_eq!(due, [(1, "every 30m".to_string()), (1, "at 11:00".to_string())]);
    assert_eq!(timers.len(), 2);
    assert_eq!(timers[0].next_ms, friday(12, 30).timestamp_millis());
    assert!(take_due(&mut timers, &now).is_empty());
}
