//! One bad file must not end the app. Release builds unwind so a panic inside a photo or metadata
//! parser can be turned into an error for that file; a panic anywhere else still ends the app at
//! once, because it may have left shared state half-changed.
use std::cell::Cell;

thread_local! {
    static GUARDED: Cell<bool> = const { Cell::new(false) };
}

/// Runs a parser on one file, turning a panic into an error. `f` must not take any of the app's locks.
pub fn file<T>(f: impl FnOnce() -> T) -> Result<T, String> {
    let outer = GUARDED.replace(true);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
    GUARDED.set(outer);
    result.map_err(|_| "This file is damaged and could not be read".into())
}

/// Ends the app on any panic outside `file`, as `panic = "abort"` did. Development builds keep going.
pub fn install() {
    if cfg!(debug_assertions) {
        return;
    }
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        report(info);
        if !GUARDED.get() {
            std::process::abort();
        }
    }));
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_panicking_parser_is_an_error_for_that_file() {
        assert_eq!(super::file(|| 7), Ok(7));
        assert!(super::file(|| panic!("bad file")).is_err());
        assert!(!super::GUARDED.get());
    }
}
