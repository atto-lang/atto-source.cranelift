//! Generated interface files for one native scalar actor.
//!
//! * `.attoabi` describes the compiled image: its symbols, compatibility IDs,
//!   state slots in heap order, and migration headers in the order the code
//!   reads them. A host in any language can check it against a loaded image.
//! * `.attoi` describes the actor: what it receives and replies, its state by
//!   name, and which versions it can be upgraded from or downgraded to.
//!
//! atto-source.llvm writes the same bytes from its own parser
//! (`backend/AttoActorInterfaceV1.hpp`). Both files are descriptions, not
//! authority: nothing in them proves which image is running.

use super::native_image::{check_restartable, upgrade_constant};
use super::{
    ActorDecl, MigrationDecl, control_canonical, fnv1a64, parse_actor, protocol_canonical,
    state_canonical,
};
use crate::sha256::hex_digest;

pub const ABI_PROFILE: &str = "atto-actor-image-int-v1";
pub const INTERFACE_FORMAT: &str = "atto-actor-interface-int-v1";

/// The two files of one actor. An actor has them exactly when it has an image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActorInterface {
    pub attoabi: String,
    pub attoi: String,
}

pub fn native_actor_interface(source: &str) -> Result<ActorInterface, String> {
    let decl = parse_actor(source)?;
    check_restartable(&decl)?;
    Ok(ActorInterface {
        attoabi: attoabi(&decl),
        attoi: attoi(&decl),
    })
}

// Every name is an ASCII identifier, so no value needs JSON escaping.

fn rows(items: Vec<String>) -> String {
    if items.is_empty() {
        "[]".into()
    } else {
        format!("[\n{}\n]", items.join(",\n"))
    }
}

fn names(list: &[String]) -> String {
    let quoted: Vec<String> = list.iter().map(|name| format!("\"{name}\"")).collect();
    format!("[{}]", quoted.join(","))
}

/// The constant a derived upgrade may give this field when it is new.
fn upgrade_value(decl: &ActorDecl, at: usize) -> String {
    upgrade_constant(decl, at).map_or("null".into(), |value| value.to_string())
}

fn attoabi(decl: &ActorDecl) -> String {
    let name = &decl.actor_type;
    let id = |canonical: &str| format!("{:016x}", fnv1a64(canonical));
    let migrations = if decl.migrations.is_empty() {
        "null".into()
    } else {
        format!("\"atto_actor_{name}_migrations_v1\"")
    };
    let fields = decl.fields.iter().enumerate().map(|(at, f)| {
        format!(
            "{{\"name\":\"{0}\",\"name_id\":\"{1}\",\"type\":\"int64\",\"mutable\":{2},\"upgrade_value\":{3}}}",
            f.name, id(&f.name), f.mutable, upgrade_value(decl, at)
        )
    });
    let blocks = decl.migrations.iter().map(|b| {
        format!(
            "{{\"direction\":\"{}\",\"fields\":{}}}",
            b.keyword(),
            names(&b.header)
        )
    });
    format!(
        "{{\"profile\":\"{ABI_PROFILE}\",\"actor\":\"{name}\",\"abi\":\"cdecl\",\"flags\":0,\n\
         \"state_schema_id\":\"{}\",\"protocol_id\":\"{}\",\"control_id\":\"{}\",\n\
         \"symbols\":{{\"descriptor\":\"atto_actor_{name}_abi_v1\",\"fields\":\"atto_actor_{name}_fields_v1\",\
         \"migrations\":{migrations},\"init\":\"oreslang_actor_{name}_init\",\"on_message\":\"oreslang_actor_{name}_on_message\"}},\n\
         \"message_type\":\"int64\",\"result_type\":\"int64\",\"replies\":{},\n\
         \"fields\":{},\n\"migrations\":{}}}\n",
        id(&state_canonical(name, &decl.fields)),
        id(&protocol_canonical(name)),
        id(&control_canonical(name)),
        decl.send.is_some(),
        rows(fields.collect()),
        rows(blocks.collect()),
    )
}

/// The headers of one direction. A block matches by name, so order is dropped.
fn versions(blocks: &[MigrationDecl], reverse: bool) -> String {
    let mut headers: Vec<Vec<String>> = blocks
        .iter()
        .filter(|b| b.reverse == reverse)
        .map(|b| {
            let mut header = b.header.clone();
            header.sort();
            header
        })
        .collect();
    headers.sort();
    let headers: Vec<String> = headers.iter().map(|h| names(h)).collect();
    format!("[{}]", headers.join(","))
}

/// `serial` is left out: it changes what the source may write, and no sender
/// or upgrade can tell the difference.
fn attoi(decl: &ActorDecl) -> String {
    let messages = format!(
        "{{\"format\":\"{INTERFACE_FORMAT}\",\"actor\":\"{}\",\"receives\":[\"int\"],\"replies\":{},\"may_panic\":true,\n",
        decl.actor_type,
        if decl.send.is_some() {
            "[\"int\"]"
        } else {
            "[]"
        },
    );
    let mut fields: Vec<(&String, String)> = decl
        .fields
        .iter()
        .enumerate()
        .map(|(at, f)| {
            let row = format!(
                "{{\"name\":\"{}\",\"type\":\"int\",\"mutable\":{},\"upgrade_value\":{}}}",
                f.name,
                f.mutable,
                upgrade_value(decl, at)
            );
            (&f.name, row)
        })
        .collect();
    fields.sort();
    let state = format!(
        "\"state\":{},\n\"upgrades_from\":{},\"downgrades_to\":{},\n",
        rows(fields.into_iter().map(|(_, row)| row).collect()),
        versions(&decl.migrations, false),
        versions(&decl.migrations, true),
    );
    // Each part has its own domain, so one can change without the other.
    let digest = |part: &str, text: &str| {
        hex_digest(format!("{INTERFACE_FORMAT}:{part}\0{text}").as_bytes())
    };
    format!(
        "{messages}{state}\"not_covered\":[\"package_identity\",\"message_names\",\"supervision\"],\n\
         \"messages_sha256\":\"{}\",\n\"state_sha256\":\"{}\"}}\n",
        digest("messages", &messages),
        digest("state", &state),
    )
}
