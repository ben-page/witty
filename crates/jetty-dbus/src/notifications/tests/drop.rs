//! Dropping the client takes its rules off the bus.

use super::*;

#[test]
fn dropping_the_client_removes_its_rules_at_once() {
    let bus = FakeBus::new();
    let c = bus.connect();
    let client = Notifications::new(&c, &identity(), unbounded::<NotificationEvent>().0).unwrap();
    drop(client);
    // A round trip on the same connection: the writes before it have reached the bus.
    request_name(&c, "org.example.Sync").unwrap();
    let removed: Vec<String> = bus
        .log()
        .iter()
        .filter(|m| m.member.as_deref() == Some("RemoveMatch"))
        .filter_map(|m| match m.body.as_slice() {
            [Value::Str(rule)] => Some(rule.clone()),
            _ => None,
        })
        .collect();
    // The owner-change rule is added twice (the watch on the server's name and the owner subscription), so each
    // is removed: a leaked owner watch would leave it once.
    let count = |rule: &str| removed.iter().filter(|r| r.as_str() == rule).count();
    let signals = MatchRule::new()
        .sender(NAME)
        .path(PATH)
        .interface(NAME)
        .to_rule_string();
    assert_eq!(count(&signals), 1, "{removed:?}");
    assert_eq!(count(&owner_rule(NAME).to_rule_string()), 2, "{removed:?}");
}
