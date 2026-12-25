use crate::{Catalog, CollectionId, Error, Filter, Result, SmartRules, VariantId, clause::Clause};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::HashMap;

const QUICK: &str = "quick";
const TARGET_KEY: &str = "target_collection";
pub const QUICK_COLLECTION_NAME: &str = "Quick Collection";

#[derive(Clone, Debug, PartialEq)]
pub struct Collection {
    pub id: CollectionId,
    pub name: String,
    /// `Some` for a smart collection, whose members come from these rules.
    pub rules: Option<SmartRules>,
    /// The set this sits in, if any.
    pub parent: Option<CollectionId>,
    /// A set only holds other collections.
    pub is_set: bool,
    /// The Quick Collection, which always exists once asked for and can't be renamed.
    pub quick: bool,
}

fn not_found(id: CollectionId) -> Error {
    Error::NotFound { kind: "collection", id: id.0 }
}

/// Members of a manual collection, or a smart collection's compiled rules.
pub(crate) fn collection_clause(conn: &Connection, id: CollectionId) -> Result<Clause> {
    let rules: Option<String> = conn
        .prepare_cached("SELECT rules FROM collections WHERE id = ?1")?
        .query_row([id], |row| row.get(0))
        .optional()?
        .ok_or(not_found(id))?;
    match rules {
        Some(json) => Ok(serde_json::from_str::<SmartRules>(&json)?.clause()),
        None => Ok(Clause::new(
            "v.id IN (SELECT variant_id FROM collection_variants WHERE collection_id = ?)",
            [id.0.into()],
        )),
    }
}

impl Catalog {
    pub fn create_collection(&self, name: &str) -> Result<CollectionId> {
        self.write(|tx| {
            tx.execute("INSERT INTO collections (name) VALUES (?1)", [name])?;
            Ok(CollectionId(tx.last_insert_rowid()))
        })
    }

    pub fn create_smart_collection(&self, name: &str, rules: &SmartRules) -> Result<CollectionId> {
        let json = serde_json::to_string(rules)?;
        self.write(|tx| {
            tx.execute(
                "INSERT INTO collections (name, rules) VALUES (?1, ?2)",
                params![name, json],
            )?;
            Ok(CollectionId(tx.last_insert_rowid()))
        })
    }

    pub fn set_smart_rules(&self, id: CollectionId, rules: &SmartRules) -> Result<()> {
        let json = serde_json::to_string(rules)?;
        self.write(|tx| {
            let changed = tx.execute(
                "UPDATE collections SET rules = ?2 WHERE id = ?1 AND rules IS NOT NULL",
                params![id, json],
            )?;
            if changed == 0 {
                return Err(not_found(id));
            }
            Ok(())
        })
    }

    pub fn collections(&self) -> Result<Vec<Collection>> {
        type Raw = (CollectionId, String, Option<String>, Option<CollectionId>, bool, bool);
        let rows: Vec<Raw> = self.read(|conn| {
            let mut statement = conn.prepare_cached(
                "SELECT id, name, rules, parent_id, is_set, special IS NOT NULL
                 FROM collections ORDER BY name COLLATE NOCASE, id",
            )?;
            let rows = statement.query_map([], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?))
            })?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })?;
        rows.into_iter()
            .map(|(id, name, json, parent, is_set, quick)| {
                let rules = json.map(|json| serde_json::from_str(&json)).transpose()?;
                Ok(Collection { id, name, rules, parent, is_set, quick })
            })
            .collect()
    }

    pub fn rename_collection(&self, id: CollectionId, name: &str) -> Result<()> {
        self.write(|tx| {
            let changed =
                tx.execute("UPDATE collections SET name = ?2 WHERE id = ?1", params![id, name])?;
            if changed == 0 {
                return Err(not_found(id));
            }
            Ok(())
        })
    }

    pub fn delete_collection(&self, id: CollectionId) -> Result<()> {
        self.write(|tx| {
            tx.execute("DELETE FROM collections WHERE id = ?1", [id])?;
            tx.execute(
                "DELETE FROM catalog_settings WHERE key = ?1 AND value = ?2",
                params![TARGET_KEY, id.0.to_string()],
            )?;
            Ok(())
        })
    }

    pub fn add_to_collection(&self, id: CollectionId, variants: &[VariantId]) -> Result<()> {
        self.write(|tx| {
            let manual: Option<bool> = tx
                .query_row(
                    "SELECT rules IS NULL AND is_set = 0 FROM collections WHERE id = ?1",
                    [id],
                    |row| row.get(0),
                )
                .optional()?;
            match manual {
                None => return Err(not_found(id)),
                Some(false) => return Err(Error::NotManual),
                Some(true) => {}
            }
            let mut statement = tx.prepare_cached(
                "INSERT OR IGNORE INTO collection_variants (collection_id, variant_id) VALUES (?1, ?2)",
            )?;
            for variant in variants {
                statement.execute(params![id, variant])?;
            }
            Ok(())
        })
    }

    pub fn remove_from_collection(&self, id: CollectionId, variants: &[VariantId]) -> Result<()> {
        self.write(|tx| {
            let mut statement = tx.prepare_cached(
                "DELETE FROM collection_variants WHERE collection_id = ?1 AND variant_id = ?2",
            )?;
            for variant in variants {
                statement.execute(params![id, variant])?;
            }
            Ok(())
        })
    }

    /// A manual collection, or a set to hold other collections, inside `parent` if given.
    pub fn create_collection_in(
        &self,
        name: &str,
        parent: Option<CollectionId>,
        is_set: bool,
    ) -> Result<CollectionId> {
        self.write(|tx| {
            check_parent(tx, None, parent)?;
            tx.execute(
                "INSERT INTO collections (name, parent_id, is_set) VALUES (?1, ?2, ?3)",
                params![name, parent, is_set],
            )?;
            Ok(CollectionId(tx.last_insert_rowid()))
        })
    }

    /// Moves a collection into a set, or out to the top level.
    pub fn move_collection(&self, id: CollectionId, parent: Option<CollectionId>) -> Result<()> {
        self.write(|tx| {
            check_parent(tx, Some(id), parent)?;
            let changed =
                tx.execute("UPDATE collections SET parent_id = ?2 WHERE id = ?1", params![id, parent])?;
            if changed == 0 {
                return Err(not_found(id));
            }
            Ok(())
        })
    }

    /// Copies a collection with its rules or members, next to the original.
    pub fn duplicate_collection(&self, id: CollectionId) -> Result<CollectionId> {
        self.write(|tx| {
            let source: Option<(String, Option<String>, Option<CollectionId>, bool)> = tx
                .query_row(
                    "SELECT name, rules, parent_id, is_set FROM collections WHERE id = ?1",
                    [id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                )
                .optional()?;
            let (name, rules, parent, is_set) = source.ok_or(not_found(id))?;
            tx.execute(
                "INSERT INTO collections (name, rules, parent_id, is_set) VALUES (?1, ?2, ?3, ?4)",
                params![format!("{name} copy"), rules, parent, is_set],
            )?;
            let copy = CollectionId(tx.last_insert_rowid());
            tx.execute(
                "INSERT INTO collection_variants (collection_id, variant_id)
                 SELECT ?2, variant_id FROM collection_variants WHERE collection_id = ?1",
                params![id, copy],
            )?;
            Ok(copy)
        })
    }

    /// Whether every one of these variants is already in the collection.
    pub fn collection_has_all(&self, id: CollectionId, variants: &[VariantId]) -> Result<bool> {
        self.read(|conn| {
            let mut statement = conn.prepare_cached(
                "SELECT 1 FROM collection_variants WHERE collection_id = ?1 AND variant_id = ?2",
            )?;
            for variant in variants {
                if !statement.exists(params![id, variant])? {
                    return Ok(false);
                }
            }
            Ok(!variants.is_empty())
        })
    }

    /// Takes every photo out of a manual collection, leaving the collection itself.
    pub fn empty_collection(&self, id: CollectionId) -> Result<()> {
        self.write(|tx| {
            tx.execute("DELETE FROM collection_variants WHERE collection_id = ?1", [id])?;
            Ok(())
        })
    }

    /// The Quick Collection, created on first use.
    pub fn quick_collection(&self) -> Result<CollectionId> {
        self.write(|tx| {
            let existing: Option<CollectionId> = tx
                .query_row("SELECT id FROM collections WHERE special = ?1", [QUICK], |row| row.get(0))
                .optional()?;
            if let Some(id) = existing {
                return Ok(id);
            }
            tx.execute(
                "INSERT INTO collections (name, special) VALUES (?1, ?2)",
                params![QUICK_COLLECTION_NAME, QUICK],
            )?;
            Ok(CollectionId(tx.last_insert_rowid()))
        })
    }

    /// Where the "add to target collection" shortcut sends photos. `None` means the Quick
    /// Collection.
    pub fn target_collection(&self) -> Result<Option<CollectionId>> {
        let id: Option<i64> = self.read(|conn| {
            let value: Option<String> = conn
                .query_row("SELECT value FROM catalog_settings WHERE key = ?1", [TARGET_KEY], |row| {
                    row.get(0)
                })
                .optional()?;
            Ok(value.and_then(|text| text.parse().ok()))
        })?;
        Ok(id.map(CollectionId))
    }

    pub fn set_target_collection(&self, id: Option<CollectionId>) -> Result<()> {
        self.write(|tx| {
            match id {
                Some(id) => tx.execute(
                    "INSERT INTO catalog_settings (key, value) VALUES (?1, ?2)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    params![TARGET_KEY, id.0.to_string()],
                )?,
                None => tx.execute("DELETE FROM catalog_settings WHERE key = ?1", [TARGET_KEY])?,
            };
            Ok(())
        })
    }

    /// How many photos each collection holds. Smart collections are counted by their rules.
    pub fn collection_counts(&self) -> Result<HashMap<CollectionId, u64>> {
        let mut counts: HashMap<CollectionId, u64> = self.read(|conn| {
            let mut statement = conn.prepare_cached(
                "SELECT collection_id, count(*) FROM collection_variants GROUP BY collection_id",
            )?;
            let rows = statement
                .query_map([], |row| Ok((row.get(0)?, row.get::<_, i64>(1)? as u64)))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })?;
        for collection in self.collections()?.into_iter().filter(|each| each.rules.is_some()) {
            let filter = Filter { collection: Some(collection.id), ..Filter::default() };
            counts.insert(collection.id, self.count(&filter)?);
        }
        Ok(counts)
    }
}

/// A new parent has to be a set and can't be the collection itself or one of its descendants.
fn check_parent(
    conn: &Connection,
    moving: Option<CollectionId>,
    parent: Option<CollectionId>,
) -> Result<()> {
    let Some(parent) = parent else {
        return Ok(());
    };
    let is_set: Option<bool> = conn
        .query_row("SELECT is_set FROM collections WHERE id = ?1", [parent], |row| row.get(0))
        .optional()?;
    if is_set != Some(true) {
        return Err(Error::BadParent);
    }
    let mut ancestor = Some(parent);
    while let Some(current) = ancestor {
        if Some(current) == moving {
            return Err(Error::BadParent);
        }
        ancestor = conn.query_row(
            "SELECT parent_id FROM collections WHERE id = ?1",
            [current],
            |row| row.get(0),
        )?;
    }
    Ok(())
}
