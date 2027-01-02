//! `atto_source_mail_schema_table_v1`: the state fields and migration blocks of
//! every general actor, in descriptor order. A runtime that loads another
//! version of an actor reads it to decide how old state becomes new state
//! (AttoSourceActorUpgradeV1.h). Every word is 8 bytes unless noted.
use super::actor_v2::{data, put32, put64};
use super::mail::export;
use super::*;
use crate::nominal_frontend::{MailDefault, MailField};
use cranelift_module::DataId;

/// AttoSourceMailSchemaV1: u32 version and size, fields, field count, blocks,
/// block count.
const SCHEMA: usize = 40;
/// AttoSourceMailFieldV1: `name:type` text, cell count, whether a default
/// exists, its word, its text.
const FIELD: usize = 56;
/// AttoSourceMailMigrationV1: 1 for `downgrade to`, fields, field count, then
/// prepare, start, resume and retire of the hook.
const MIGRATION: usize = 56;

/// A constant table and the addresses in it.
#[derive(Default)]
struct Table {
    bytes: Vec<u8>,
    data: Vec<(usize, DataId)>,
    functions: Vec<(usize, FuncId)>,
}
impl Table {
    fn records(count: usize, size: usize) -> Self {
        Self {
            bytes: vec![0; count * size],
            ..Self::default()
        }
    }
    fn text(
        &mut self,
        module: &mut ObjectModule,
        name: &str,
        offset: usize,
        text: &str,
    ) -> Result<(), String> {
        put64(&mut self.bytes, offset + 8, text.len() as u64);
        let mut content = text.as_bytes().to_vec();
        content.resize(content.len().max(1), 0);
        self.data.push((offset, data(module, name, content)?));
        Ok(())
    }
    fn describe(mut self, module: &mut ObjectModule) -> DataDescription {
        self.bytes.resize(self.bytes.len().max(8), 0);
        let mut table = DataDescription::new();
        table.set_align(8);
        table.define(self.bytes.into_boxed_slice());
        for (offset, id) in self.data {
            let value = module.declare_data_in_data(id, &mut table);
            table.write_data_addr(offset as u32, value, 0);
        }
        for (offset, id) in self.functions {
            let value = module.declare_func_in_data(id, &mut table);
            table.write_function_addr(offset as u32, value);
        }
        table
    }
    fn local(self, module: &mut ObjectModule, name: &str) -> Result<DataId, String> {
        let table = self.describe(module);
        let id = module
            .declare_data(name, Linkage::Local, false, false)
            .map_err(|failure| failure.to_string())?;
        module
            .define_data(id, &table)
            .map_err(|failure| failure.to_string())?;
        Ok(id)
    }
}

fn fields(module: &mut ObjectModule, name: &str, fields: &[MailField]) -> Result<DataId, String> {
    let mut table = Table::records(fields.len(), FIELD);
    for (index, field) in fields.iter().enumerate() {
        let base = index * FIELD;
        table.text(module, &format!("{name}_{index}"), base, &field.text)?;
        put64(&mut table.bytes, base + 16, field.cells as u64);
        let Some(default) = &field.default else {
            continue;
        };
        // Older programs refuse an image in which an array has a default.
        let has_default = *default != MailDefault::Empty;
        put64(&mut table.bytes, base + 24, u64::from(has_default));
        match default {
            MailDefault::Empty => put64(&mut table.bytes, base + 32, 1),
            MailDefault::Word(value) => put64(&mut table.bytes, base + 32, *value as u64),
            MailDefault::Text(text) => {
                table.text(module, &format!("{name}_{index}_default"), base + 40, text)?;
            }
        }
    }
    table.local(module, name)
}

pub(super) fn emit(
    module: &mut ObjectModule,
    graph: &FunctionGraph<'_>,
    program: &Program,
) -> Result<(), String> {
    let mut schemas = Table::records(program.mail_actors.len(), SCHEMA);
    for (index, actor) in program.mail_actors.iter().enumerate() {
        let base = index * SCHEMA;
        put32(&mut schemas.bytes, base, 1);
        put32(&mut schemas.bytes, base + 4, SCHEMA as u32);
        let own = fields(
            module,
            &format!("atto_mail_schema_{index}_fields"),
            &actor.fields,
        )?;
        schemas.data.push((base + 8, own));
        put64(&mut schemas.bytes, base + 16, actor.fields.len() as u64);
        let mut blocks = Table::records(actor.migrations.len(), MIGRATION);
        for (at, block) in actor.migrations.iter().enumerate() {
            let offset = at * MIGRATION;
            put64(&mut blocks.bytes, offset, u64::from(block.reverse));
            let name = format!("atto_mail_schema_{index}_migration_{at}");
            let header = fields(module, &name, &block.fields)?;
            blocks.data.push((offset + 8, header));
            put64(&mut blocks.bytes, offset + 16, block.fields.len() as u64);
            let task = block.task;
            let (prepare, _) = *graph.task_v2_prepare.get(&task).ok_or("E_TASK_PREPARE")?;
            let (start, resume, retire) = *graph.tasks.get(&task).ok_or("E_TASK_CALLBACK")?;
            for (slot, function) in [prepare, start, resume, retire].into_iter().enumerate() {
                blocks.functions.push((offset + 24 + slot * 8, function));
            }
        }
        let blocks = blocks.local(module, &format!("atto_mail_schema_{index}_migrations"))?;
        schemas.data.push((base + 24, blocks));
        put64(&mut schemas.bytes, base + 32, actor.migrations.len() as u64);
    }
    let mut table = schemas.describe(module);
    export(module, "atto_source_mail_schema_table_v1", &mut table)
}
