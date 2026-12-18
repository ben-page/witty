//! Turn a narrow set of Git and OpenSSH questions into safe window text.
//! Never display a raw prompt, URL, username, key path or arbitrary remote banner.

use witty_core::git::write::Prompt;

pub(super) fn parse(raw: &str) -> Option<(Prompt, String)> {
    let prompt = raw.trim();
    if raw.len() > super::MAX_QUESTION || raw.contains('\0') {
        return None;
    }
    if prompt.starts_with("The authenticity of host '") {
        return verification(prompt).map(|s| (Prompt::Host, s));
    }
    if prompt.chars().any(witty_core::git::label_control) {
        return None;
    }
    for (start, kind, label) in [
        ("Username for '", Prompt::Username, "Git username"),
        ("Password for '", Prompt::Secret, "Git password or token"),
    ] {
        if let Some(url) = prompt
            .strip_prefix(start)
            .and_then(|p| p.strip_suffix("':"))
        {
            let (scheme, address) = url.split_once("://")?;
            let transport = match scheme {
                "https" => "HTTPS",
                "http" => "unencrypted HTTP",
                "ssh" | "git+ssh" => "SSH",
                _ => return None,
            };
            let authority = address.split(['/', '?', '#']).next()?;
            let server = authority.rsplit('@').next()?;
            return host(server).then(|| (kind, format!("{label} for {server} over {transport}")));
        }
    }
    if let Some(login) = prompt.strip_suffix("'s password:") {
        let (_, server) = login.rsplit_once('@')?;
        return host(server).then(|| (Prompt::Secret, format!("SSH password for {server}")));
    }
    // ssh-keygen -Y sign quotes the path directly. ssh prefixes its key path
    // with "key". Neither form should expose the path in the window.
    let signing = prompt
        .strip_prefix("Enter passphrase for \"")
        .and_then(|rest| rest.strip_suffix("\":"))
        .is_some_and(|path| !path.is_empty() && !path.contains('"'));
    let label = if signing
        || prompt.starts_with("Enter passphrase for key ") && prompt.ends_with(':')
        || prompt == "Enter passphrase:"
    {
        "SSH key passphrase"
    } else if prompt.starts_with("Enter PIN for ") && prompt.ends_with(':') {
        "Security key PIN"
    } else if prompt.eq_ignore_ascii_case("Verification code:") {
        "SSH verification code"
    } else if prompt.eq_ignore_ascii_case("Password:") {
        "SSH password"
    } else {
        return None;
    };
    Some((Prompt::Secret, label.to_owned()))
}

fn host(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 320
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-:[]".contains(&b))
}

fn verification(prompt: &str) -> Option<String> {
    let mut lines = prompt.lines();
    let subject = lines
        .next()?
        .strip_prefix("The authenticity of host '")?
        .strip_suffix("' can't be established.")?;
    let server = match subject.split_once(" (") {
        Some((name, address)) if host(address.strip_suffix(')')?) => name,
        Some(_) => return None,
        None => subject,
    };
    if !host(server) {
        return None;
    }
    let (algorithm, fingerprint) = lines
        .next()?
        .strip_suffix('.')?
        .split_once(" key fingerprint is ")?;
    if !matches!(
        algorithm,
        "RSA" | "ECDSA" | "ED25519" | "DSA" | "ECDSA-SK" | "ED25519-SK"
    ) || !valid_fingerprint(fingerprint)
    {
        return None;
    }
    let mut rest = lines.rev();
    let confirm = rest.next()?;
    if !matches!(
        confirm,
        "Are you sure you want to continue connecting (yes/no/[fingerprint])?"
            | "Are you sure you want to continue connecting (yes/no)?"
    ) || rest.any(|line| line.contains("fingerprint") || line.contains("WARNING"))
    {
        return None;
    }
    Some(format!(
        "Verify the SSH host key for {server}.\n{algorithm}   {fingerprint}\nOnly accept after checking this fingerprint with a trusted source. SSH may remember the key."
    ))
}

fn valid_fingerprint(value: &str) -> bool {
    if let Some(digest) = value.strip_prefix("SHA256:") {
        let unpadded = digest.strip_suffix('=').unwrap_or(digest);
        unpadded.len() == 43
            && unpadded
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"+/".contains(&b))
    } else if let Some(digest) = value.strip_prefix("MD5:") {
        digest.len() == 47
            && digest
                .split(':')
                .all(|byte| byte.len() == 2 && byte.bytes().all(|b| b.is_ascii_hexdigit()))
    } else {
        false
    }
}
