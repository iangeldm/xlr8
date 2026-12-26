//! The nine optional features of xlr8 (SPEC 42): what each one is, and which
//! are on. They are part of the binary; one that is off shows nothing and has
//! no threads, processes, timers or state.

pub mod hangup;
pub mod memory;
pub mod migrate;
pub mod threads;
pub mod usage;

use crate::ui::icons::Icon;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ExtensionId {
    Api,
    Sql,
    Browser,
    Remote,
    Ssh,
    LanguageServers,
    Linters,
    AiCommit,
    Utilities,
}

/// What the Extensions view says about one.
pub struct ExtensionSpec {
    pub id: ExtensionId,
    /// Its key in `config.json`, under `extensions`.
    pub key: &'static str,
    pub name: &'static str,
    /// One line, in the list.
    pub summary: &'static str,
    /// In the detail.
    pub description: &'static str,
    pub adds: &'static [&'static str],
    pub works_with: &'static [(ExtensionId, &'static str)],
    pub icon: Icon,
}

static SPECS: [ExtensionSpec; ExtensionId::COUNT] = [
    ExtensionSpec {
        id: ExtensionId::Api,
        key: "api",
        name: "API Client",
        summary: "Send HTTP requests and keep them with the project",
        description: "Projects of requests with folders, environments, authentication and a \
                      history of responses, saved as files you can commit.",
        adds: &[
            "The API tab in the tools panel",
            "Request windows",
            "The API page in Settings",
            "The API commands of the palette",
        ],
        works_with: &[(
            ExtensionId::Browser,
            "Either one turns on the detection of the local servers your terminals start",
        )],
        icon: Icon::Send,
    },
    ExtensionSpec {
        id: ExtensionId::Sql,
        key: "sql",
        name: "SQL Client",
        summary: "Browse and query SQLite and PostgreSQL",
        description: "Connections with a tree of their tables, query windows with results you \
                      can export, and a history per connection. Turning it off keeps the query \
                      windows for the next time.",
        adds: &[
            "The SQL tab in the tools panel",
            "Query windows",
            "\u{201c}Open in SQL\u{201d} for the SQLite files of the project",
            "The SQL page in Settings",
            "The SQL commands of the palette",
        ],
        works_with: &[],
        icon: Icon::Database,
    },
    ExtensionSpec {
        id: ExtensionId::Browser,
        key: "browser",
        name: "Browser",
        summary: "See your local servers and pages next to the terminal",
        description: "A browser panel that opens the servers your terminals start, with device \
                      sizes and developer tools, and a live preview of HTML files. Without it, \
                      links open in the system's browser.",
        adds: &[
            "The Browser tab in the tools panel",
            "Live Preview of HTML files",
            "The browser options in Settings",
            "The browser commands of the palette",
        ],
        works_with: &[
            (ExtensionId::Ssh, "Opens the forwarded ports of a host here"),
            (
                ExtensionId::Api,
                "Either one turns on the detection of the local servers your terminals start",
            ),
        ],
        icon: Icon::Globe,
    },
    ExtensionSpec {
        id: ExtensionId::Remote,
        key: "remote",
        name: "Remote",
        summary: "Use your terminals from your phone over Tailscale",
        description: "Serves the open terminals to the devices you approve, only inside your \
                      tailnet. Turning the extension on never opens the access: that is a \
                      separate switch in Settings.",
        adds: &[
            "The Remote page in Settings",
            "The status dot in the top bar",
            "The Remote commands of the palette",
        ],
        works_with: &[],
        icon: Icon::Smartphone,
    },
    ExtensionSpec {
        id: ExtensionId::Ssh,
        key: "ssh",
        name: "SSH",
        summary: "Open hosts in tabs with blocks and port forwarding",
        description: "Profiles for your hosts, and the ones of ~/.ssh/config, with command \
                      blocks on the host, forwarded ports and saved passwords. Typing \
                      \u{201c}ssh host\u{201d} in a terminal works with or without it.",
        adds: &[
            "The SSH profiles and the hosts of ~/.ssh/config",
            "Port forwarding from the tab",
            "The SSH page in Settings",
        ],
        works_with: &[(
            ExtensionId::Browser,
            "Opens the forwarded ports of a host in the browser panel",
        )],
        icon: Icon::Server,
    },
    ExtensionSpec {
        id: ExtensionId::LanguageServers,
        key: "language_servers",
        name: "Language Servers",
        summary: "Types, imports, definitions and errors while you edit",
        description: "Runs the language server of the file you are editing. Each server is a \
                      separate program; the ones below can be installed from here.",
        adds: &[
            "Completion with types and imports",
            "Go to definition, hover and quick fixes",
            "Errors and warnings of the project",
            "The language server options in Settings",
        ],
        works_with: &[(
            ExtensionId::Linters,
            "Linters skip the checks that a running server already does",
        )],
        icon: Icon::FileCode,
    },
    ExtensionSpec {
        id: ExtensionId::Linters,
        key: "linters",
        name: "Linters & Formatters",
        summary: "Run the project's linters and formatters",
        description: "Finds the linter and the formatter that the project uses and runs them on \
                      save or on request.",
        adds: &[
            "Diagnostics of command-line linters",
            "Format, by hand or on save",
            "The linter and formatter options in Settings",
        ],
        works_with: &[(
            ExtensionId::LanguageServers,
            "Without servers, tsc and cargo run here too",
        )],
        icon: Icon::Check,
    },
    ExtensionSpec {
        id: ExtensionId::AiCommit,
        key: "ai_commit",
        name: "AI Commit Messages",
        summary: "Write the commit message from the staged changes",
        description: "Sends the diff to the OpenRouter model you choose, with your own key, only \
                      when you press the button.",
        adds: &["The AI button in Changes", "The AI options in Settings"],
        works_with: &[],
        icon: Icon::Pencil,
    },
    ExtensionSpec {
        id: ExtensionId::Utilities,
        key: "utilities",
        name: "Text Utilities",
        summary: "Encode, format and convert text from the palette",
        description: "Small tools for text in the command palette. They use nothing until you \
                      open one, so turning them off only makes the palette shorter.",
        adds: &["The Utility entries of the palette"],
        works_with: &[],
        icon: Icon::FileCog,
    },
];

impl ExtensionId {
    pub const COUNT: usize = 9;

    /// The ones of this build, in the order of the view.
    pub const ALL: &'static [ExtensionId] = &[
        ExtensionId::Api,
        #[cfg(feature = "sql")]
        ExtensionId::Sql,
        #[cfg(feature = "browser")]
        ExtensionId::Browser,
        ExtensionId::Remote,
        ExtensionId::Ssh,
        ExtensionId::LanguageServers,
        ExtensionId::Linters,
        ExtensionId::AiCommit,
        ExtensionId::Utilities,
    ];

    pub fn spec(self) -> &'static ExtensionSpec {
        &SPECS[self as usize]
    }
}

/// All nine, the ones that this build leaves out too.
pub fn specs() -> &'static [ExtensionSpec] {
    &SPECS
}

/// A set of extensions: one bit each.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ExtensionSet(u16);

impl ExtensionSet {
    /// Every extension of this build.
    pub fn all() -> Self {
        ExtensionId::ALL.iter().copied().collect()
    }

    /// `all`, `none`, or keys with commas between them.
    pub fn parse(text: &str) -> Result<Self, String> {
        match text {
            "all" => return Ok(Self::all()),
            "none" => return Ok(Self::default()),
            _ => {}
        }
        text.split(',')
            .map(|key| {
                let mut ids = ExtensionId::ALL.iter().copied();
                ids.find(|id| id.spec().key == key)
                    .ok_or_else(|| format!("there is no extension {key:?}"))
            })
            .collect()
    }

    pub const fn contains(self, id: ExtensionId) -> bool {
        self.0 & (1 << id as u16) != 0
    }

    /// The ones of both.
    pub const fn with(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub fn set(&mut self, id: ExtensionId, on: bool) {
        if on {
            self.0 |= 1 << id as u16;
        } else {
            self.0 &= !(1 << id as u16);
        }
    }
}

impl FromIterator<ExtensionId> for ExtensionSet {
    fn from_iter<I: IntoIterator<Item = ExtensionId>>(ids: I) -> Self {
        let mut set = Self::default();
        for id in ids {
            set.set(id, true);
        }
        set
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtensionState {
    Off,
    On,
    /// Turned off from outside the view while it had work open: it ends with
    /// that work.
    TurningOff,
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn extensions_have_unique_keys_and_match_the_build() {
        let left_out =
            usize::from(!cfg!(feature = "sql")) + usize::from(!cfg!(feature = "browser"));
        assert_eq!(ExtensionId::ALL.len(), 9 - left_out);
        assert_eq!(
            ExtensionId::ALL.contains(&ExtensionId::Sql),
            cfg!(feature = "sql")
        );
        assert_eq!(
            ExtensionId::ALL.contains(&ExtensionId::Browser),
            cfg!(feature = "browser")
        );
        let keys: HashSet<_> = SPECS.iter().map(|s| s.key).collect();
        assert_eq!(keys.len(), ExtensionId::COUNT);
        for (i, spec) in SPECS.iter().enumerate() {
            assert_eq!(spec.id as usize, i, "{}", spec.key);
            assert_eq!(spec.id.spec().key, spec.key);
            assert!(!spec.adds.is_empty(), "{}", spec.key);
            assert!(spec.works_with.iter().all(|(id, _)| *id != spec.id));
        }
    }

    #[test]
    fn extensions_set_keeps_one_bit_each() {
        let mut set = ExtensionSet::default();
        assert!(ExtensionId::ALL.iter().all(|&id| !set.contains(id)));
        set.set(ExtensionId::Utilities, true);
        set.set(ExtensionId::Api, true);
        set.set(ExtensionId::Api, true);
        assert!(set.contains(ExtensionId::Utilities) && set.contains(ExtensionId::Api));
        set.set(ExtensionId::Api, false);
        assert_eq!(set, [ExtensionId::Utilities].into_iter().collect());
        assert!(
            ExtensionId::ALL
                .iter()
                .all(|&id| ExtensionSet::all().contains(id))
        );
    }
}
