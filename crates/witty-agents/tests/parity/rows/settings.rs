use super::{Check, LaunchRequest, ParityCase, integration, support};
use serde_json::Value;

fn parsed(bytes: &[u8]) -> Result<Value, String> {
    serde_json::from_slice(bytes).map_err(|e| format!("invalid settings: {e}"))
}

// Preserve user objects recursively, including handlers inside arrays that gain entries.
fn contains(merged: &Value, original: &Value) -> bool {
    match (merged, original) {
        (Value::Object(m), Value::Object(o)) => o
            .iter()
            .all(|(k, v)| m.get(k).is_some_and(|new| contains(new, v))),
        (Value::Array(m), Value::Array(o)) => o.iter().all(|v| m.contains(v)),
        _ => merged == original,
    }
}

pub fn launch_hooks(c: &ParityCase) -> Check {
    let launch = c
        .adapter
        .launch_plan(&LaunchRequest {
            terminal: support::t(1),
            argv: c.expect.processes[0].argv.clone(),
        })
        .ok_or("no launch hook plan")?;
    let decode = c
        .expect
        .launch_settings
        .ok_or("no decoder for launch settings")?;
    let settings = decode(&launch)?;
    let global = integration(c)?
        .global_integration()
        .ok_or("no global hooks to compare")?;
    let addition = parsed(global.addition.as_bytes())?;
    if settings != addition || !global.addition.contains("witty-server hook") {
        return Err(format!(
            "launch hooks {settings} differ from guarded global hooks {addition}"
        ));
    }
    Ok(())
}

pub fn global_hooks(c: &ParityCase) -> Check {
    let hooks = integration(c)?;
    let global = hooks
        .global_integration()
        .ok_or("missing global integration")?;
    if Some(&global.path) != c.expect.settings_path.as_ref() {
        return Err(format!(
            "settings at {}, expected {:?}",
            global.path, c.expect.settings_path
        ));
    }
    let addition = parsed(global.addition.as_bytes())?;
    if !global.addition.contains("WITTY_HOOK_SOCKET")
        || !global.addition.contains("witty-server hook")
    {
        return Err("missing hook guard or marker".into());
    }
    let user = parsed(c.expect.settings).expect("invalid user settings sample");
    for current in [None, Some(c.expect.settings)] {
        if hooks.integration_present(current) {
            return Err("claimed hooks already installed".into());
        }
        let out = hooks
            .apply_integration(current)
            .map_err(|e| e.to_string())?;
        let merged = parsed(&out)?;
        if !hooks.integration_present(Some(&out)) || !contains(&merged, &addition) {
            return Err("merged settings missing the proposed hooks".into());
        }
        if hooks
            .apply_integration(Some(&out))
            .map_err(|e| e.to_string())?
            != out
        {
            return Err("second application changed settings".into());
        }
        if current.is_some() && !contains(&merged, &user) {
            return Err("lost user settings or hooks".into());
        }
    }
    Ok(())
}
