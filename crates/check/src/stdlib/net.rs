//! `std.net`: the methods of the `Net` capability and of the connections and servers it makes,
//! each of which can fail with a `NetError`. The ones that wait take `timeout=`, a `Duration`.

use super::{Module, no_checks, no_functions};
use crate::builtins::{Method, reads};
use crate::types::Type;

pub(crate) const MODULE: Module =
    Module { functions: &[], result: no_functions, method, construct: no_checks };

fn method(type_name: &str, name: &str) -> Option<Method> {
    let fails = |ty: Type| Type::result(ty, Type::named("NetError"));
    Some(match (type_name, name) {
        ("Net", "_connect") => reads(&[Type::Str, Type::Int], fails(Type::named("Connection"))),
        ("Net", "_listen") => reads(&[Type::Int, Type::Str], fails(Type::named("Server"))),
        // A `Net` that only connects out, one that only listens, and one that reaches only the
        // hosts named, connecting out.
        ("Net", "client" | "server") => reads(&[], Type::named("Net")),
        ("Net", "hosts") => reads(&[Type::list(Type::Str)], Type::named("Net")),
        // Upgrades a plain connection, for protocols that start without TLS.
        ("Connection", "start_tls") => reads(&[Type::Str], fails(Type::Unit)),
        // `_body` is what a server reads a request's body with, once `_room_for_body` has taken
        // room for that many bytes among every server's bodies, false when they already fill it.
        ("Connection", "read" | "_body") => reads(&[Type::Int], fails(Type::Bytes)),
        ("Connection", "_room_for_body") => reads(&[Type::Int], Type::Bool),
        ("Connection", "read_line") => reads(&[], fails(Type::optional(Type::Str))),
        // A request's head in one call, within the most bytes, header lines and blank lines
        // before it given, as std.net's private `Head`.
        ("Connection", "_read_head") => {
            reads(&[Type::Int, Type::Int, Type::Int], fails(Type::named("Head")))
        }
        // `bytes` or a `str`, which the call checks.
        ("Connection", "write") => reads(&[Type::Unknown], fails(Type::Unit)),
        // A response's head and its body, in one write, with no block made for the two joined:
        // what std.net's `write_response` sends.
        ("Connection", "_write_parts") => reads(&[Type::Str, Type::Bytes], fails(Type::Unit)),
        ("Connection" | "Server" | "UdpSocket", "close") => reads(&[], Type::Unit),
        ("Server", "_accept") => reads(&[], fails(Type::named("Connection"))),
        // `_stop_on`, what `stop_on` is written with: drains when the program's asked to stop, its
        // rounds given this long. `_reads_within`: has every read of the next message done within
        // this long of its first byte, together, as a server gives a request's head and body.
        ("Server", "_stop_on") | ("Connection", "_reads_within") => {
            reads(&[Type::named("Duration")], Type::Unit)
        }
        // Whether its server's draining, so it should answer this message and close.
        ("Connection", "draining") => reads(&[], Type::Bool),
        ("Net", "get" | "post") => reads(&[Type::Str], fails(Type::named("Response"))),
        ("Net", "request") => reads(&[Type::Str, Type::Str], fails(Type::named("Response"))),
        ("Net", "script") => reads(&[Type::Str, Type::named("Response")], Type::Unit),
        ("Net", "requests") => reads(&[], Type::list(Type::Str)),
        ("Response", "text") => reads(&[], Type::Str),
        // The port is written `port=`, or left out for any free one.
        ("Net", "_udp") => reads(&[Type::Int, Type::Str], fails(Type::named("UdpSocket"))),
        ("UdpSocket", "receive") => reads(&[], fails(Type::named("Packet"))),
        // `bytes` or a `str`, which the call checks, and an address.
        ("UdpSocket", "send_to") => reads(&[Type::Unknown, Type::Str], fails(Type::Unit)),
        _ => return None,
    })
}

