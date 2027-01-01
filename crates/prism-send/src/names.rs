//! Ready-made device names: a colour and a beam ("Blue Beam"). One is picked at random the first
//! time; the user can choose another or type their own.

use serde::Serialize;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Preset {
    pub name: &'static str,
    /// The colour of the device's badge.
    pub color: &'static str,
}

pub const PRESETS: &[Preset] = &[
    Preset {
        name: "Pink Beam",
        color: "#ec4899",
    },
    Preset {
        name: "White Beam",
        color: "#e5e7eb",
    },
    Preset {
        name: "Blue Beam",
        color: "#3b82f6",
    },
    Preset {
        name: "Violet Beam",
        color: "#8b5cf6",
    },
    Preset {
        name: "Green Beam",
        color: "#22c55e",
    },
    Preset {
        name: "Amber Beam",
        color: "#f59e0b",
    },
    Preset {
        name: "Coral Beam",
        color: "#fb7185",
    },
    Preset {
        name: "Teal Beam",
        color: "#14b8a6",
    },
    Preset {
        name: "Gold Beam",
        color: "#eab308",
    },
    Preset {
        name: "Silver Beam",
        color: "#94a3b8",
    },
    Preset {
        name: "Ruby Beam",
        color: "#e11d48",
    },
    Preset {
        name: "Indigo Beam",
        color: "#6366f1",
    },
    Preset {
        name: "Cyan Beam",
        color: "#06b6d4",
    },
    Preset {
        name: "Lime Beam",
        color: "#84cc16",
    },
    Preset {
        name: "Orange Beam",
        color: "#f97316",
    },
    Preset {
        name: "Red Beam",
        color: "#ef4444",
    },
    Preset {
        name: "Mint Beam",
        color: "#34d399",
    },
    Preset {
        name: "Lilac Beam",
        color: "#c084fc",
    },
    Preset {
        name: "Rose Beam",
        color: "#f43f5e",
    },
    Preset {
        name: "Azure Beam",
        color: "#0ea5e9",
    },
];

/// A random ready-made name.
pub fn random_name() -> &'static str {
    let mut b = [0u8; 2];
    let _ = getrandom::fill(&mut b);
    PRESETS[(u16::from_le_bytes(b) as usize) % PRESETS.len()].name
}

/// A device name as it may be shown and sent: trimmed, single-line, at most 48 characters, and
/// without marks that turn the text around it.
pub fn clean_alias(alias: &str) -> String {
    let one_line: String = alias
        .chars()
        .filter(|c| !crate::fsutil::invisible(*c))
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let trimmed = one_line.split_whitespace().collect::<Vec<_>>().join(" ");
    trimmed.chars().take(48).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_a_beam() {
        let n = random_name();
        assert!(n.ends_with(" Beam"));
        assert!(PRESETS.iter().any(|p| p.name == n));
    }

    #[test]
    fn cleans_names() {
        assert_eq!(clean_alias("  My\n Laptop\t "), "My Laptop");
        assert_eq!(clean_alias(&"x".repeat(80)).len(), 48);
        assert_eq!(clean_alias("Žluťoučký Beam"), "Žluťoučký Beam");
        assert_eq!(clean_alias("\u{202E}maeB\u{2066} \u{200B}"), "maeB");
    }
}
