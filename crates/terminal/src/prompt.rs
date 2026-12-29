/// Lightweight prompt detector for SSH/Linux/PowerShell scrollback jumps
/// without requiring remote shell integration (OSC 133).
pub(super) fn looks_like_prompt(line: &str) -> bool {
    let trimmed = line.trim_start();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.starts_with("$ ")
        || trimmed.starts_with("# ")
        || trimmed.starts_with("❯ ")
        || trimmed.starts_with(">>> ")
    {
        return true;
    }
    if trimmed.starts_with("PS ") && trimmed.contains('>') {
        return true;
    }
    if let (Some(at), Some(colon)) = (trimmed.find('@'), trimmed.find(':'))
        && at > 0
        && at < colon
        && !trimmed[..at].contains(' ')
    {
        let after = &trimmed[colon + 1..];
        if after.contains("$ ")
            || after.contains("# ")
            || after.ends_with('$')
            || after.ends_with('#')
        {
            return true;
        }
    }
    false
}

/// Extract the command typed after a shell prompt, if any.
pub(super) fn extract_prompt_command(line: &str) -> Option<&str> {
    let trimmed = line.trim_start();
    if trimmed.is_empty() {
        return None;
    }
    let after = if let Some(rest) = trimmed.strip_prefix("$ ") {
        rest
    } else if let Some(rest) = trimmed.strip_prefix("# ") {
        rest
    } else if let Some(rest) = trimmed.strip_prefix("❯ ") {
        rest
    } else if let Some(rest) = trimmed.strip_prefix(">>> ") {
        rest
    } else if trimmed.starts_with("PS ")
        && let Some((_, rest)) = trimmed.split_once("> ")
    {
        rest
    } else if let (Some(at), Some(colon)) = (trimmed.find('@'), trimmed.find(':'))
        && at > 0
        && at < colon
        && !trimmed[..at].contains(' ')
    {
        let tail = &trimmed[colon + 1..];
        if let Some((_, rest)) = tail.split_once("$ ") {
            rest
        } else if let Some((_, rest)) = tail.split_once("# ") {
            rest
        } else {
            return None;
        }
    } else {
        return None;
    };
    let cmd = after.trim();
    (!cmd.is_empty()).then_some(cmd)
}
