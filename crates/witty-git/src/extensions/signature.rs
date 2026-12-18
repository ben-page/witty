//! Verify the selected object, including the original tag rather than the peeled
//! commit. Only known verifier records can contribute to the displayed status.

use super::{Details, Problem, Task, complete, manage};
use crate::parse::{label, oid};
use witty_core::git::RefKind;

pub(super) fn tag(task: &Task<'_>, row: u32) -> Result<Details, Problem> {
    let target = manage::reference(task, row, &[RefKind::Tag])?;
    if complete(&task.read, &["cat-file", "-t", target.oid], 32)? != b"tag\n" {
        return Ok(Details::Signature {
            at: target.oid.to_owned(),
            status: "Unsigned lightweight tag. Inspect the commit separately.".into(),
        });
    }
    inspect(task, target.oid, true)
}

pub(super) fn inspect(task: &Task<'_>, at: &str, tag: bool) -> Result<Details, Problem> {
    if !oid(at.as_bytes()) {
        return Err(Problem::invalid());
    }
    let command = if tag { "verify-tag" } else { "verify-commit" };
    let out = task.git(
        &[command.into(), "--raw".into(), "--".into(), at.into()],
        &[],
        &[],
        &[0, 1, 128],
    )?;
    if out.cut {
        return Err(Problem::new("The signature report is too large to verify."));
    }
    let text = String::from_utf8_lossy(&out.stderr);
    let status = report(out.code, &text);
    Ok(Details::Signature {
        at: at.to_owned(),
        status,
    })
}

fn report(code: i32, text: &str) -> String {
    if code == 0 {
        let mut message = String::from("Verified signature");
        for line in text.lines() {
            if let Some(signer) = line
                .strip_prefix("[GNUPG:] GOODSIG ")
                .or_else(|| line.strip_prefix("Good \"git\" signature "))
            {
                message.push('\n');
                message.push_str(&label(signer.as_bytes()));
            }
            if let Some(fp) = line
                .strip_prefix("[GNUPG:] VALIDSIG ")
                .and_then(|v| v.split_whitespace().next())
            {
                message.push_str("\nFingerprint ");
                message.push_str(&label(fp.as_bytes()));
            }
            if line.starts_with("[GNUPG:] TRUST_UNDEFINED")
                || line.starts_with("[GNUPG:] TRUST_NEVER")
            {
                message.push_str("\nThe signing identity is untrusted.");
            }
        }
        return message;
    }
    if code == 1 && (text.is_empty() || text.contains("no signature found")) {
        "Unsigned object.".to_owned()
    } else if text.contains("BADSIG") || text.contains("BAD signature") {
        "Invalid signature. The signed data did not match.".to_owned()
    } else if text.contains("NO_PUBKEY") {
        "Unknown signing key. Import the signer's public key and check its fingerprint.".to_owned()
    } else if text.contains("EXPKEYSIG") || text.contains("EXPSIG") || text.contains("REVKEYSIG") {
        "The signature or signing key has expired or been revoked.".to_owned()
    } else {
        "Could not verify the signature. Install the configured verifier (gpg, gpgsm or ssh-keygen). For SSH, set gpg.ssh.allowedSignersFile and check the signer.".to_owned()
    }
}
