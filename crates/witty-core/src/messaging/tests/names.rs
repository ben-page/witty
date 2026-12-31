//! Ids, names and who can be addressed.

use super::*;

#[test]
fn ids_are_shown_and_parsed() {
    assert_eq!(PartyId::from(12).to_string(), "a12");
    assert_eq!(MessageId::from(34).to_string(), "m34");
    assert_eq!("a12".parse(), Ok(PartyId::from(12)));
    assert_eq!("m34".parse(), Ok(MessageId::from(34)));
    for bad in [
        "",
        "a",
        "12",
        "A12",
        "m12",
        "a+1",
        "a-1",
        "a 1",
        "a01",
        "a0",
        "a1 ",
        "a1.0",
        "aé",
        "a99999999999999999999",
    ] {
        assert_eq!(
            bad.parse::<PartyId>(),
            Err(SendError::UnknownAgent),
            "{bad:?}"
        );
    }
    assert_eq!("a34".parse::<MessageId>(), Err(SendError::UnknownMessage));
}

#[test]
fn names_that_repeat_are_refused_with_candidates() {
    let (mut m, a, b, c) = three();
    m.agent_seen(seen(3, "Level map", 103, "s-c"), NOW);
    let refused = m.resolve(a, "Level map");
    assert_eq!(refused, Err(SendError::Ambiguous(vec![b, c])));
    assert_eq!(
        refused.unwrap_err().to_string(),
        "More than one open agent matches: a2, a3. Use one of these ids."
    );
    assert_eq!(m.resolve(b, "Level map"), Ok(c), "never the caller itself");
}

#[test]
fn an_id_wins_over_a_name() {
    let (mut m, a, b, c) = three();
    m.agent_seen(seen(3, &b.to_string(), 103, "s-c"), NOW);
    assert_eq!(m.resolve(a, &b.to_string()), Ok(b));
    // Text in an id's form is never a name, so no agent can pass itself off under an id that has gone.
    m.agent_seen(seen(3, "a99", 103, "s-c"), NOW);
    assert_eq!(m.resolve(a, "a99"), Err(SendError::UnknownAgent));
    assert_eq!(m.resolve(a, &format!(" {c}\n")), Ok(c));
}

#[test]
fn a_name_matches_without_its_status_glyph() {
    let (mut m, a, b, _) = three();
    for title in [
        "✳ Level map",
        "⠋ Level map",
        "✳\u{fe0f} Level map",
        "· ✻ Level map",
    ] {
        m.agent_seen(seen(2, title, 102, "s-b"), NOW);
        assert_eq!(m.party(b).unwrap().name, "Level map");
        assert_eq!(m.resolve(a, "Level map"), Ok(b), "{title:?}");
        assert_eq!(m.resolve(a, title), Ok(b), "{title:?}");
    }
    m.agent_seen(seen(2, "🚀 Launch ✳", 102, "s-b"), NOW);
    assert_eq!(m.party(b).unwrap().name, "🚀 Launch ✳");
}

/// The agent of [`three`] in terminal 2 or 3, in a tab renamed to `tab`.
fn tabbed(t: u64, name: &str, tab: Option<&str>) -> SeenAgent {
    let (pid, session) = [(102, "s-b"), (103, "s-c")][usize::from(t == 3)];
    SeenAgent {
        tab_name: tab.map(str::to_owned),
        ..seen(t, name, pid, session)
    }
}

#[test]
fn a_renamed_tab_is_a_second_name() {
    let (mut m, a, b, _) = three();
    m.agent_seen(tabbed(2, "Level map", Some("✳ The\nmap\u{202e}")), NOW);
    assert_eq!(m.party(b).unwrap().tab_name.as_deref(), Some("The map"));
    for to in ["The map", "✳ The map", "Level map"] {
        assert_eq!(m.resolve(a, to), Ok(b), "{to:?}");
    }
    assert_eq!(m.resolve(b, "The map"), Err(SendError::ToSelf));
    let saved = m.saved();
    assert_eq!(Mailbox::restore(saved.clone(), 6).saved(), saved);
    m.agent_seen(tabbed(2, "Level map", None), NOW);
    assert_eq!(m.resolve(a, "The map"), Err(SendError::UnknownAgent));
    m.agent_seen(tabbed(2, "Level map", Some(" ✳ \n")), NOW);
    assert_eq!(m.party(b).unwrap().tab_name, None, "nothing is left of it");
}

#[test]
fn a_tab_name_that_repeats_a_title_is_ambiguous() {
    let (mut m, a, b, c) = three();
    m.agent_seen(tabbed(3, "Loot", Some("Level map")), NOW);
    assert_eq!(
        m.resolve(a, "Level map"),
        Err(SendError::Ambiguous(vec![b, c]))
    );
    assert_eq!(m.resolve(a, "Loot"), Ok(c));
    m.agent_seen(tabbed(3, "Loot", Some("Loot")), NOW);
    assert_eq!(m.resolve(a, "Loot"), Ok(c), "one agent, however named");
}

#[test]
fn an_id_wins_over_a_tab_name() {
    let (mut m, a, b, _) = three();
    m.agent_seen(tabbed(3, "Loot", Some(&b.to_string())), NOW);
    assert_eq!(m.resolve(a, &b.to_string()), Ok(b));
    m.agent_seen(tabbed(3, "Loot", Some("a99")), NOW);
    assert_eq!(m.resolve(a, "a99"), Err(SendError::UnknownAgent));
}

#[test]
fn a_line_break_in_a_name_is_a_space() {
    let (mut m, a, b, _) = three();
    m.agent_seen(seen(2, "Level\r\nmap\u{2028}two", 102, "s-b"), NOW);
    assert_eq!(m.party(b).unwrap().name, "Level map two");
    assert_eq!(m.resolve(a, "Level map two"), Ok(b));
    assert_eq!(m.resolve(a, "Level\nmap two"), Ok(b));
}

#[test]
fn a_hostile_name_is_one_short_printable_line() {
    let long = "x".repeat(100_000);
    let wide = "é ".repeat(5_000);
    for (raw, want) in [
        ("a\u{1b}[31mred\u{7}", Some("a [31mred")),
        ("say \"hi\" 'now'", Some("say \"hi\" 'now'")),
        ("Lev\u{202e}el\u{200b} map", Some("Level map")),
        ("  \t ", Some("Claude Code")),
        ("✳", Some("Claude Code")),
        (long.as_str(), None),
        (wide.as_str(), None),
    ] {
        let (mut m, a, b, _) = three();
        m.agent_seen(seen(2, raw, 102, "s-b"), NOW);
        let name = m.party(b).unwrap().name.clone();
        if let Some(want) = want {
            assert_eq!(name, want);
        }
        assert!(name.chars().count() <= MAX_DISPLAY_NAME);
        assert!(!name.chars().any(char::is_control));
        assert_eq!(m.resolve(a, &name), Ok(b), "{name:?}");
        let saved = m.saved();
        assert_eq!(Mailbox::restore(saved.clone(), 6).saved(), saved);
    }
}

#[test]
fn an_empty_name_names_no_one() {
    let (m, a, ..) = three();
    for to in ["", " \n", "✳", "nobody"] {
        assert_eq!(m.resolve(a, to), Err(SendError::UnknownAgent), "{to:?}");
    }
}

#[test]
fn to_self_is_refused() {
    let (mut m, a, ..) = three();
    assert_eq!(send(&mut m, a, a), Err(SendError::ToSelf));
    assert_eq!(m.resolve(a, "Encounters"), Err(SendError::ToSelf));
    assert_eq!(m.resolve(a, &a.to_string()), Err(SendError::ToSelf));
}

#[test]
fn only_an_open_agent_can_be_named() {
    let (mut m, a, b, c) = three();
    sent(&mut m, a, b);
    sent(&mut m, a, c);
    m.agent_left(term(2));
    m.terminal_closed(term(3), NOW);
    for to in [
        b.to_string(),
        c.to_string(),
        "Level map".into(),
        "Loot".into(),
    ] {
        assert_eq!(m.resolve(a, &to), Err(SendError::UnknownAgent), "{to}");
    }
    assert_eq!(send(&mut m, a, b), Err(SendError::UnknownAgent));
    assert_eq!(send(&mut m, b, a), Err(SendError::UnknownAgent));
    assert!(m.party_at(term(2)).is_none());
    assert_eq!(m.open_parties().map(|p| p.id).collect::<Vec<_>>(), [a]);
}

#[test]
fn an_agent_turned_off_is_refused_both_ways_and_keeps_its_mail_quiet() {
    let (mut m, a, b, _) = three();
    let id = sent(&mut m, a, b);
    m.set_enabled(b, false);
    assert_eq!(m.resolve(a, "Level map"), Err(SendError::TurnedOff));
    assert_eq!(m.resolve(a, &b.to_string()), Err(SendError::TurnedOff));
    assert_eq!(send(&mut m, a, b), Err(SendError::TurnedOff));
    assert_eq!(send(&mut m, b, a), Err(SendError::TurnedOff));
    assert_eq!(
        (m.next_due(|_| true), m.due_notices(NOW, |_| true)),
        (None, vec![])
    );
    m.set_enabled(b, true);
    assert_eq!(m.due_notices(NOW, |_| true), [b]);
    assert_eq!(state(&m, id), Delivery::Notified);
}

#[test]
fn a_terminal_turned_off_stays_off_for_its_next_agent() {
    let (mut m, a, b, _) = three();
    m.set_enabled(b, false);
    m.agent_left(term(2));
    let next = m.agent_seen(seen(2, "New", 202, "s-n"), NOW);
    assert_ne!(next, b);
    assert_eq!(send(&mut m, a, next), Err(SendError::TurnedOff));
}

/// The user's Off holds for the session, with a message kept that names it or without.
#[test]
fn an_agent_turned_off_is_still_off_after_a_cold_start() {
    for with_a_message in [false, true] {
        let (mut m, a, b, _) = three();
        if with_a_message {
            sent(&mut m, a, b);
        }
        m.set_enabled(b, false);
        let mut m = Mailbox::restore(m.saved(), 6);
        m.keep_terminals(|_| false);
        let a = m.agent_seen(seen(11, "Encounters", 301, "s-a"), NOW);
        let again = m.agent_seen(seen(12, "Level map", 302, "s-b"), NOW);
        assert_eq!(again, b, "{with_a_message}");
        assert_eq!(send(&mut m, a, b), Err(SendError::TurnedOff));
    }
}

#[test]
fn an_agent_turned_off_is_still_off_in_another_terminal() {
    let (mut m, a, b, _) = three();
    m.set_enabled(b, false);
    m.terminal_closed(term(2), NOW);
    assert_eq!(m.agent_seen(seen(12, "Level map", 302, "s-b"), NOW), b);
    assert_eq!(send(&mut m, a, b), Err(SendError::TurnedOff));
}

/// Without a session nothing would tell that it came back.
#[test]
fn an_agent_turned_off_without_a_session_goes_with_its_terminal() {
    let (mut m, _, _, _) = three();
    let d = m.agent_seen(seen(4, "Four", 104, ""), NOW);
    m.set_enabled(d, false);
    m.terminal_closed(term(4), NOW);
    assert!(m.party(d).is_none());
}

#[test]
fn a_shown_text_holds_nothing_that_changes_how_it_reads() {
    for plain in ["", "one\n\ttwo", "héllo 日本 👩\u{200d}💻"] {
        assert!(
            matches!(shown_text(plain), std::borrow::Cow::Borrowed(t) if t == plain),
            "{plain:?}"
        );
    }
    for (raw, shown) in [
        ("a\r\nb\rc", "a\nb\nc"),
        ("a\u{2028}b\u{2029}c", "a\nb\nc"),
        ("\u{1b}[31mred\u{7}\0", "[31mred"),
        (
            "pay\u{202e}lla\u{202c} \u{2066}x\u{2069}\u{200f}",
            "paylla x",
        ),
        ("hid\u{200b}den\u{feff}\u{e0041}\u{85}", "hidden"),
    ] {
        assert_eq!(shown_text(raw), shown, "{raw:?}");
        assert!(shown_text(raw).len() <= raw.len());
    }
}

/// The saved messages could not be read. Until the user answers, the question comes in later starts too.
#[test]
fn agents_that_ask_first_do_so_after_another_cold_start() {
    let mut m = Mailbox::restore(SavedMailbox::default(), 6);
    m.ask_every_pair();
    m.keep_terminals(|_| false);
    m.agent_seen(seen(1, "Encounters", 101, "s-a"), NOW);
    m.agent_seen(seen(2, "Level map", 102, "s-b"), NOW);
    let mut m = Mailbox::restore(m.saved(), 6);
    m.keep_terminals(|_| false);
    let a = m.agent_seen(seen(11, "Encounters", 301, "s-a"), NOW);
    let b = m.agent_seen(seen(12, "Level map", 302, "s-b"), NOW);
    asked(&mut m, a, b);
}

/// Each session that was in a terminal that is off is off too. Those are no reason to forget a Stop, nor who asks first.
#[test]
fn sessions_that_are_off_push_out_no_stop_and_no_question() {
    let (mut m, a, b, _) = three();
    m.set_pair_stopped(a, b, true);
    m.ask_every_pair();
    m.agent_seen(seen(4, "Music", 104, "s-d"), NOW);
    m.agent_seen(seen(5, "Sound", 105, "s-e"), NOW);
    let first = m.agent_seen(seen(9, "Off", 900, "s-off"), NOW);
    m.set_enabled(first, false);
    // As a later start has it: agents that are new ask nobody.
    let mut m = Mailbox::restore(m.saved(), 6);
    m.keep_terminals(|_| true);
    for t in [1, 2, 4, 5] {
        m.terminal_closed(term(t), NOW);
    }
    for i in 0..201 {
        m.agent_seen(seen(9, "Off", 1000 + i, &format!("s-off-{i}")), NOW);
        m.agent_left(term(9));
    }
    assert_eq!(m.pairs().filter(|p| p.stopped.is_some()).count(), 1);
    let d = m.agent_seen(seen(14, "Music", 304, "s-d"), NOW);
    let e = m.agent_seen(seen(15, "Sound", 305, "s-e"), NOW);
    asked(&mut m, d, e);
}
