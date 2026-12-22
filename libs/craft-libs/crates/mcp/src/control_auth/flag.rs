//! The `--control-token VALUE` argument.

use super::Token;

/// The flag that carries a token chosen by the user.
pub const TOKEN_FLAG: &str = "--control-token";

/// Take `--control-token VALUE` (or `--control-token=VALUE`) out of `args`, returning the token
/// and the other arguments in order. A missing value, a value that starts with `--` (the next
/// flag), a value that is not a [`Token`], or the flag given twice is an error: never a random
/// token in silence. Arguments after a bare `--` are passed through untouched.
pub fn take_token_flag(args: Vec<String>) -> Result<(Option<Token>, Vec<String>), String> {
    let mut token = None;
    let mut rest = Vec::with_capacity(args.len());
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let value = if arg == TOKEN_FLAG {
            args.next().ok_or_else(|| format!("{TOKEN_FLAG} needs a value"))?
        } else if let Some(value) = arg.strip_prefix(TOKEN_FLAG).and_then(|v| v.strip_prefix('=')) {
            value.to_string()
        } else {
            let end = arg == "--";
            rest.push(arg);
            if end {
                rest.extend(args.by_ref());
            }
            continue;
        };
        if value.starts_with("--") {
            return Err(format!("{TOKEN_FLAG} needs a value, not another flag (a value starting with `--`)"));
        }
        if token.is_some() {
            return Err(format!("{TOKEN_FLAG} given twice"));
        }
        token = Some(Token::parse(&value).map_err(|e| format!("{TOKEN_FLAG}: {e}"))?);
    }
    Ok((token, rest))
}
