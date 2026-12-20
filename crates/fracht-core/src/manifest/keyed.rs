//! Reading a table key by key.

use serde::Deserialize;
use serde::de::{self, DeserializeSeed, Deserializer};

/// What a table says to a key it does not have.
#[derive(Clone, Copy)]
pub(super) enum Unknown {
    /// What serde says for a struct.
    Field,
    /// A table below `[target.'cfg(…)']`, named by what follows that,
    /// and the keys its unconditional table has.
    Conditional { table: &'static str, unconditional: &'static [&'static str] },
}

/// A key of a table. Anything not in `allowed` is refused at the key's line.
#[derive(Clone, Copy)]
pub(super) struct Key {
    pub(super) allowed: &'static [&'static str],
    pub(super) unknown: Unknown,
}

impl<'de> DeserializeSeed<'de> for Key {
    type Value = &'static str;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        let key = String::deserialize(deserializer)?;
        if let Some(allowed) = self.allowed.iter().find(|allowed| **allowed == key) {
            return Ok(allowed);
        }
        let Unknown::Conditional { table, unconditional } = self.unknown else {
            return Err(de::Error::unknown_field(&key, self.allowed));
        };
        let table = format!("[target.'cfg(…)'{table}]");
        let keys: Vec<String> = self.allowed.iter().map(|key| format!("`{key}`")).collect();
        let keys = match keys.split_last() {
            Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
            _ => keys.concat(),
        };
        let mut message = if unconditional.contains(&key.as_str()) {
            format!("`{key}` cannot be made conditional; {table} takes {keys}")
        } else {
            format!("unknown key `{key}` under {table}; it takes {keys}")
        };
        if key.ends_with("dependencies") {
            message.push_str(&format!(
                "\n  dependencies are the same on every system; declare them under [{key}]"
            ));
        }
        Err(de::Error::custom(message))
    }
}

/// Deserializes a table key by key, so that the lists of a [`Lists`] can be
/// keys of the table itself: `#[serde(flatten)]` would lose the line of an
/// error in them, and refuses no unknown key. Every key is optional.
macro_rules! keyed_table {
    (
        $type:ty, $expecting:expr, $unknown:expr,
        { $($key:expr => $($field:ident).+),* $(,)? }
    ) => {
        impl<'de> Deserialize<'de> for $type {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                const KEYS: &[&str] = &[$($key),*];
                struct Fields;
                impl<'de> Visitor<'de> for Fields {
                    type Value = $type;

                    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                        f.write_str($expecting)
                    }

                    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<$type, A::Error> {
                        let mut table = <$type>::default();
                        let seed = Key { allowed: KEYS, unknown: $unknown };
                        while let Some(key) = map.next_key_seed(seed)? {
                            $(if key == $key {
                                table.$($field).+ = map.next_value()?;
                                continue;
                            })*
                            map.next_value::<IgnoredAny>()?;
                        }
                        Ok(table)
                    }
                }
                deserializer.deserialize_map(Fields)
            }
        }
    };
}

/// Deserializes a table below `[target.'cfg(…)']`. `$table` is its name after that.
macro_rules! conditional_table {
    (
        $type:ty, $table:literal,
        unconditional: [$($unconditional:literal),*],
        { $($key:expr => $($field:ident).+),* $(,)? }
    ) => {
        keyed_table!(
            $type,
            concat!("the table [target.'cfg(…)'", $table, "]"),
            Unknown::Conditional { table: $table, unconditional: &[$($unconditional),*] },
            { $($key => $($field).+),* }
        );
    };
}

pub(super) use {conditional_table, keyed_table};
