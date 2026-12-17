//! The GPU power preference a window asks for.

use std::ffi::OsStr;

use witty_ui::GpuPower;

/// The power preference this window asks for: `WGPU_POWER_PREF` when wgpu's own parser
/// accepts its value, else `[gpu] power_preference` ([`GpuPower::resolve`]). A value wgpu does
/// not accept is logged and ignored.
pub(crate) fn gpu_power(settings: &witty_config::Settings) -> GpuPower {
    let env = eframe::wgpu::PowerPreference::from_env();
    let raw = std::env::var_os("WGPU_POWER_PREF");
    if power_pref_ignored(raw.as_deref(), env) {
        tracing::warn!(
            value = ?raw,
            "WGPU_POWER_PREF is not low, high or none; using gpu.power_preference"
        );
    }
    GpuPower::resolve(env, settings.gpu.power_preference)
}

/// Whether `WGPU_POWER_PREF` holds a value wgpu ignored: `raw` is the variable as set (`None`:
/// unset), `parsed` what wgpu's parser made of it.
fn power_pref_ignored(raw: Option<&OsStr>, parsed: Option<eframe::wgpu::PowerPreference>) -> bool {
    raw.is_some() && parsed.is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_power_pref_wgpu_did_not_accept_is_reported() {
        use eframe::wgpu::PowerPreference as Wgpu;
        let os = |s: &str| std::ffi::OsString::from(s);
        // Unset, or a value wgpu took: nothing to report.
        assert!(!power_pref_ignored(None, None));
        assert!(!power_pref_ignored(
            Some(&os("high")),
            Some(Wgpu::HighPerformance)
        ));
        assert!(!power_pref_ignored(Some(&os("LOW")), Some(Wgpu::LowPower)));
        // Set, but wgpu made nothing of it: a misspelling, or empty.
        assert!(power_pref_ignored(Some(&os("medium")), None));
        assert!(power_pref_ignored(Some(&os("")), None));
    }
}
