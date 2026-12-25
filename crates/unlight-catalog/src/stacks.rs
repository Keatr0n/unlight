//! Stacks: photos grouped under one cover, as bursts and brackets are. A collapsed stack
//! shows only its cover in the library. Membership is a column on the variant, so listing a
//! page never needs more than a lookup by stack.

use crate::{Catalog, Error, Result, StackId, VariantId};
use rusqlite::{OptionalExtension, Transaction, params};
use std::collections::BTreeMap;

fn not_found(id: VariantId) -> Error {
    Error::NotFound { kind: "variant", id: id.0 }
}

/// Dissolves stacks left with fewer than two members and gives a stack whose cover went away
/// a new one, so nothing is ever hidden behind a cover that doesn't exist.
pub(crate) fn tidy_stacks(tx: &Transaction) -> Result<()> {
    tx.execute_batch(
        "DELETE FROM stacks WHERE id NOT IN (
             SELECT stack_id FROM variants WHERE stack_id IS NOT NULL
             GROUP BY stack_id HAVING count(*) >= 2);
         UPDATE stacks SET cover_id = (SELECT min(v.id) FROM variants v WHERE v.stack_id = stacks.id)
             WHERE cover_id IS NULL;",
    )?;
    Ok(())
}

fn stack_of(tx: &Transaction, variant: VariantId) -> Result<Option<StackId>> {
    tx.query_row("SELECT stack_id FROM variants WHERE id = ?1", [variant], |row| row.get(0))
        .optional()?
        .ok_or(not_found(variant))
}

/// Puts the variants in one stack, merging any stacks they were already in. The first of
/// `ids` becomes the cover unless it already belonged to a stack. A caller making many stacks
/// passes `tidy: false` and tidies once at the end, since tidying looks at every stack.
fn stack_together(tx: &Transaction, ids: &[VariantId], tidy: bool) -> Result<Option<StackId>> {
    let mut existing = Vec::new();
    for id in ids {
        if let Some(stack) = stack_of(tx, *id)?
            && !existing.contains(&stack)
        {
            existing.push(stack);
        }
    }
    let target = match existing.first() {
        Some(stack) => *stack,
        None => {
            let Some(cover) = ids.first() else {
                return Ok(None);
            };
            tx.execute("INSERT INTO stacks (cover_id, collapsed) VALUES (?1, 1)", [cover])?;
            StackId(tx.last_insert_rowid())
        }
    };
    for stack in existing.iter().skip(1) {
        tx.execute("UPDATE variants SET stack_id = ?1 WHERE stack_id = ?2", params![target, stack])?;
        tx.execute("DELETE FROM stacks WHERE id = ?1", [stack])?;
    }
    for id in ids {
        tx.execute("UPDATE variants SET stack_id = ?2 WHERE id = ?1", params![id, target])?;
    }
    if tidy {
        tidy_stacks(tx)?;
    }
    Ok(Some(target))
}

impl Catalog {
    /// Groups the variants into one stack. Needs at least two.
    pub fn stack(&self, ids: &[VariantId]) -> Result<Option<StackId>> {
        if ids.len() < 2 {
            return Ok(None);
        }
        self.write(|tx| stack_together(tx, ids, true))
    }

    /// Dissolves every stack any of these variants is in.
    pub fn unstack(&self, ids: &[VariantId]) -> Result<()> {
        self.write(|tx| {
            for id in ids {
                if let Some(stack) = stack_of(tx, *id)? {
                    tx.execute("DELETE FROM stacks WHERE id = ?1", [stack])?;
                }
            }
            Ok(())
        })
    }

    pub fn stack_members(&self, stack: StackId) -> Result<Vec<VariantId>> {
        self.read(|conn| {
            let mut statement = conn.prepare_cached(
                "SELECT v.id FROM variants v JOIN photos p ON p.id = v.photo_id
                 WHERE v.stack_id = ?1 ORDER BY p.capture_time, p.file_name COLLATE NOCASE, v.id",
            )?;
            let ids = statement.query_map([stack], |row| row.get(0))?;
            Ok(ids.collect::<rusqlite::Result<_>>()?)
        })
    }

    /// Collapses or expands the stacks these variants are in.
    pub fn set_stacks_collapsed(&self, ids: &[VariantId], collapsed: bool) -> Result<()> {
        self.write(|tx| {
            for id in ids {
                if let Some(stack) = stack_of(tx, *id)? {
                    tx.execute(
                        "UPDATE stacks SET collapsed = ?2 WHERE id = ?1",
                        params![stack, collapsed],
                    )?;
                }
            }
            Ok(())
        })
    }

    /// Collapses or expands every stack in the catalog.
    pub fn set_all_stacks_collapsed(&self, collapsed: bool) -> Result<()> {
        self.write(|tx| {
            tx.execute("UPDATE stacks SET collapsed = ?1", [collapsed])?;
            Ok(())
        })
    }

    /// Makes a variant the cover of the stack it's in.
    pub fn set_stack_cover(&self, id: VariantId) -> Result<()> {
        self.write(|tx| {
            let stack = stack_of(tx, id)?;
            if let Some(stack) = stack {
                tx.execute("UPDATE stacks SET cover_id = ?2 WHERE id = ?1", params![stack, id])?;
            }
            Ok(())
        })
    }

    /// Stacks photos shot within `gap_seconds` of the one before, among the unstacked
    /// masters of `ids`. Returns how many stacks were made.
    pub fn auto_stack(&self, ids: &[VariantId], gap_seconds: i64) -> Result<usize> {
        self.write(|tx| {
            let mut times = BTreeMap::new();
            let mut statement = tx.prepare_cached(
                "SELECT p.capture_time, p.file_name, v.id FROM variants v
                 JOIN photos p ON p.id = v.photo_id
                 WHERE v.id = ?1 AND v.stack_id IS NULL AND v.copy_name IS NULL
                   AND p.capture_time IS NOT NULL",
            )?;
            for id in ids {
                let found: Option<(i64, String, VariantId)> = statement
                    .query_row([id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
                    .optional()?;
                if let Some((time, name, variant)) = found {
                    times.insert((time, name, variant.0), variant);
                }
            }
            drop(statement);
            let ordered: Vec<(i64, VariantId)> =
                times.into_iter().map(|((time, ..), variant)| (time, variant)).collect();
            let mut made = 0;
            let mut group: Vec<VariantId> = Vec::new();
            let mut last = i64::MIN;
            for (time, variant) in ordered.into_iter().chain(std::iter::once((i64::MAX, VariantId(0)))) {
                let continues = !group.is_empty() && time.saturating_sub(last) <= gap_seconds;
                if !continues {
                    if group.len() > 1 {
                        stack_together(tx, &group, false)?;
                        made += 1;
                    }
                    group.clear();
                }
                if time != i64::MAX {
                    group.push(variant);
                    last = time;
                }
            }
            tidy_stacks(tx)?;
            Ok(made)
        })
    }

    /// Stacks each master with its virtual copies, the master as cover.
    pub fn stack_with_copies(&self, ids: &[VariantId]) -> Result<usize> {
        self.write(|tx| {
            let mut made = 0;
            for id in ids {
                let photo: Option<i64> = tx
                    .query_row("SELECT photo_id FROM variants WHERE id = ?1", [id], |row| row.get(0))
                    .optional()?;
                let Some(photo) = photo else { continue };
                let mut statement = tx.prepare_cached(
                    "SELECT id FROM variants WHERE photo_id = ?1 ORDER BY copy_name IS NOT NULL, id",
                )?;
                let members: Vec<VariantId> = statement
                    .query_map([photo], |row| row.get(0))?
                    .collect::<rusqlite::Result<_>>()?;
                drop(statement);
                if members.len() > 1 && stack_together(tx, &members, false)?.is_some() {
                    made += 1;
                }
            }
            tidy_stacks(tx)?;
            Ok(made)
        })
    }
}
