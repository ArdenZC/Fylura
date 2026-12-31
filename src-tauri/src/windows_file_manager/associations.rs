use super::{FileManagerStatus, OPEN_FILES, OPEN_FOLDER};

const DIRECTORY: &str = r"Software\Classes\Directory\shell";
const DRIVE: &str = r"Software\Classes\Drive\shell";
const WIN_E: &str =
    r"Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\opennewwindow\command";
const VERB: &str = "Fylura.open";

pub(super) struct Entry {
    pub key: String,
    pub name: &'static str,
    pub value: String,
}

pub(super) struct Route {
    pub command: Entry,
    pub selector: Entry,
}

pub(super) fn routes(exe: &str) -> [Route; 3] {
    let folder = |shell: &str| Route {
        command: Entry {
            key: format!(r"{shell}\{VERB}\command"),
            name: "",
            value: format!(r#""{exe}" {OPEN_FOLDER} "%1.""#),
        },
        selector: Entry {
            key: shell.to_owned(),
            name: "",
            value: VERB.to_owned(),
        },
    };
    [
        folder(DIRECTORY),
        folder(DRIVE),
        Route {
            command: Entry {
                key: WIN_E.into(),
                name: "",
                value: format!(r#""{exe}" {OPEN_FILES}"#),
            },
            selector: Entry {
                key: WIN_E.into(),
                name: "DelegateExecute",
                value: String::new(),
            },
        },
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Value {
    Missing,
    Exact,
    Foreign,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Snapshot {
    pub command: Value,
    pub selector: Value,
    // A custom verb with its own delegate bypasses the expected command.
    pub other_handler: bool,
}

impl Snapshot {
    pub fn owns_command(self) -> bool {
        self.command == Value::Exact
    }
    pub fn owns_selector(self, route: &Route) -> bool {
        self.selector == Value::Exact
            && (self.owns_command()
                || (self.command == Value::Missing && route.selector.value == VERB))
    }
}

pub(super) fn status(routes: &[Route; 3], values: &[Snapshot]) -> FileManagerStatus {
    if values
        .iter()
        .all(|v| v.owns_command() && v.selector == Value::Exact && !v.other_handler)
    {
        FileManagerStatus::Enabled
    } else if routes
        .iter()
        .zip(values)
        .any(|(route, v)| v.owns_command() || v.owns_selector(route))
    {
        FileManagerStatus::Partial
    } else if values
        .iter()
        .all(|v| v.command == Value::Missing && v.selector == Value::Missing && !v.other_handler)
    {
        FileManagerStatus::Disabled
    } else {
        FileManagerStatus::Conflict
    }
}

// Never overwrite a user preference. The original value for every successful
// installation is absence, so restoration needs no parallel preferences store.
pub(super) fn changes<'a>(
    routes: &'a [Route; 3],
    values: &[Snapshot],
    enable: bool,
) -> Vec<&'a Entry> {
    let mut result = Vec::new();
    if enable && status(routes, values) != FileManagerStatus::Disabled {
        return result;
    }
    for (route, value) in routes.iter().zip(values) {
        if enable {
            result.extend([&route.command, &route.selector]);
        } else {
            if value.owns_selector(route) {
                result.push(&route.selector);
            }
            if value.owns_command() {
                result.push(&route.command);
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::{Value::*, *};
    const EMPTY: Snapshot = Snapshot {
        command: Missing,
        selector: Missing,
        other_handler: false,
    };
    const OURS: Snapshot = Snapshot {
        command: Exact,
        selector: Exact,
        other_handler: false,
    };
    const EXE: &str = r"C:\Program Files\Fylura\fylura.exe";

    #[test]
    fn only_clean_entries_can_be_enabled_and_restored() {
        let routes = routes(EXE);
        assert_eq!(status(&routes, &[EMPTY; 3]), FileManagerStatus::Disabled);
        let plan = changes(&routes, &[EMPTY; 3], true);
        assert_eq!(plan.len(), 6);
        assert!(plan[..5].iter().all(|entry| entry.name.is_empty()));
        assert_eq!(plan[5].name, "DelegateExecute");
        assert_eq!(
            plan[0].value,
            r#""C:\Program Files\Fylura\fylura.exe" --fylura-open-folder "%1.""#
        );
        assert_eq!(plan[2].value, plan[0].value);
        assert_eq!(
            plan[4].value,
            r#""C:\Program Files\Fylura\fylura.exe" --fylura-open-files"#
        );
        assert!(plan
            .iter()
            .all(|entry| entry.key.starts_with(r"Software\Classes\")));
        assert_eq!(status(&routes, &[OURS; 3]), FileManagerStatus::Enabled);
        assert!(changes(&routes, &[OURS; 3], true).is_empty());
        assert_eq!(changes(&routes, &[OURS; 3], false).len(), 6);
        assert!(changes(&routes, &[EMPTY; 3], false).is_empty());
    }

    #[test]
    fn decline_each_foreign_default_and_preserve_reassigned_handlers() {
        let routes = routes(EXE);
        for i in 0..3 {
            for conflict in [
                Snapshot {
                    command: Foreign,
                    ..EMPTY
                },
                Snapshot {
                    selector: Foreign,
                    ..EMPTY
                },
                Snapshot {
                    other_handler: true,
                    ..EMPTY
                },
            ] {
                let mut values = [EMPTY; 3];
                values[i] = conflict;
                assert_eq!(status(&routes, &values), FileManagerStatus::Conflict);
                assert!(changes(&routes, &values, true).is_empty());
                assert!(changes(&routes, &values, false).is_empty());
            }
        }
        let changed = [
            Snapshot {
                selector: Foreign,
                ..OURS
            },
            OURS,
            Snapshot {
                command: Foreign,
                ..OURS
            },
        ];
        assert_eq!(status(&routes, &changed), FileManagerStatus::Partial);
        let removal = changes(&routes, &changed, false);
        assert_eq!(removal.len(), 3);
        assert!(removal.iter().all(|e| e.key != WIN_E && e.key != DIRECTORY));
        let empty_delegate_only = [
            EMPTY,
            EMPTY,
            Snapshot {
                selector: Exact,
                ..EMPTY
            },
        ];
        assert_eq!(
            status(&routes, &empty_delegate_only),
            FileManagerStatus::Conflict
        );
        assert!(changes(&routes, &empty_delegate_only, false).is_empty());
    }
}
