// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

//! The DNS wire format (RFC 1035) as far as the proxy needs it: read one question, rebuild it, refuse it, and filter
//! an answer. Port of that part of `harness/runs/egress_proxy.ts`. Every function reads bytes from outside: all
//! lengths are checked and the work is bounded by the size of the packet.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

const HEADER: usize = 12;
/// The labels of a name on the wire, its terminating zero included (RFC 1035 2.3.4).
const MAX_WIRE_NAME: usize = 255;

fn u16_at(buf: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*buf.get(at)?, *buf.get(at + 1)?]))
}

/// A name at `at` with compression pointers followed: its labels and the offset after it in place.
fn read_name(buf: &[u8], at: usize) -> Option<(Vec<&[u8]>, usize)> {
    let mut labels = Vec::new();
    let (mut i, mut end, mut size) = (at, None, 1);
    for _ in 0..128 {
        let len = *buf.get(i)?;
        match len {
            0 => return Some((labels, end.unwrap_or(i + 1))),
            0xc0.. => {
                let low = *buf.get(i + 1)?;
                end.get_or_insert(i + 2);
                i = usize::from(u16::from_be_bytes([len & 0x3f, low]));
            }
            0x40..0xc0 => return None,
            _ => {
                let label = buf.get(i + 1..i + 1 + usize::from(len))?;
                size += label.len() + 1;
                if size > MAX_WIRE_NAME {
                    return None;
                }
                labels.push(label);
                i += 1 + usize::from(len);
            }
        }
    }
    None
}

/// The labels of the first question's name and the offset after it; `None` when cut short, too long, or written with a
/// compression pointer (malformed in a query).
fn read_qname(buf: &[u8]) -> Option<(Vec<&[u8]>, usize)> {
    let mut labels = Vec::new();
    let (mut i, mut size) = (HEADER, 1);
    loop {
        let len = usize::from(*buf.get(i)?);
        if len == 0 {
            return Some((labels, i + 1));
        }
        if len >= 0x40 {
            return None;
        }
        let label = buf.get(i + 1..i + 1 + len)?;
        size += len + 1;
        if size > MAX_WIRE_NAME {
            return None;
        }
        labels.push(label);
        i += 1 + len;
    }
}

fn joined(labels: &[&[u8]]) -> String {
    let mut name = String::new();
    for (i, label) in labels.iter().enumerate() {
        if i > 0 {
            name.push('.');
        }
        name.extend(label.iter().map(|&b| char::from(b)));
    }
    name
}

/// The first question's name, for the record of a refused packet; empty when it cannot be read.
pub fn question_name(buf: &[u8]) -> String {
    read_qname(buf).map_or_else(String::new, |(labels, _)| joined(&labels))
}

/// What the proxy takes from a query.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "the TS `DnsQuery` object")]
pub struct Query {
    /// The name asked for, labels joined with dots.
    pub name: String,
    /// The record type.
    pub kind: u16,
    /// The class.
    pub class: u16,
    /// The UDP size of an EDNS record.
    pub edns_size: Option<u16>,
}

/// Reads a plain query with exactly one question; `None` (refuse) for anything else. A label holds printable ASCII
/// only, and no dot: joined with dots, the labels are the name and nothing else.
pub fn parse_query(buf: &[u8]) -> Option<Query> {
    let (labels, end) = read_qname(buf)?;
    let kind = u16_at(buf, end)?;
    let class = u16_at(buf, end + 2)?;
    // Not a reply, no other opcode, exactly one question.
    if buf.get(2)? & 0xf8 != 0 || u16_at(buf, 4)? != 1 {
        return None;
    }
    if labels
        .iter()
        .any(|l| l.iter().any(|&b| !(0x21..=0x7e).contains(&b) || b == b'.'))
    {
        return None;
    }
    // The first additional record; EDNS is type 41 on the root name, its class the UDP size.
    let extra = end + 4;
    let edns = u16_at(buf, 6)? == 0
        && u16_at(buf, 8)? == 0
        && u16_at(buf, 10)? > 0
        && extra + 11 <= buf.len()
        && buf[extra] == 0
        && u16_at(buf, extra + 1) == Some(41);
    Some(Query {
        name: joined(&labels),
        kind,
        class,
        edns_size: if edns { u16_at(buf, extra + 3) } else { None },
    })
}

/// The packet sent upstream for an allowed query: the id and flags of `packet`, one question for `name`, and an EDNS
/// record that carries only the UDP size when the query had one.
pub fn build_query(packet: &[u8], query: &Query, name: &str) -> Vec<u8> {
    let mut out: Vec<u8> = packet.iter().copied().take(4).collect();
    out.extend([0, 1, 0, 0, 0, 0, 0, u8::from(query.edns_size.is_some())]);
    for label in name.split('.') {
        // A name that was decided on has labels of at most 63 bytes, else the resolver refuses it.
        out.push(u8::try_from(label.len()).unwrap_or(63).min(63));
        out.extend(label.bytes().take(63));
    }
    out.push(0);
    out.extend(query.kind.to_be_bytes());
    out.extend(query.class.to_be_bytes());
    if let Some(size) = query.edns_size {
        out.extend([0, 0, 41]);
        out.extend(size.to_be_bytes());
        out.extend([0; 6]);
    }
    out
}

/// Whether `answer` answers the question that was sent: its id, one question, the same name (letter case aside), type
/// and class.
pub fn answers_query(answer: &[u8], sent: &[u8]) -> bool {
    let Some((labels, end)) = read_qname(sent) else {
        return false;
    };
    let same_name = read_name(answer, HEADER).is_some_and(|(got, got_end)| {
        got_end == end
            && got.len() == labels.len()
            && got
                .iter()
                .zip(&labels)
                .all(|(a, b)| a.eq_ignore_ascii_case(b))
    });
    answer.len() >= end + 4
        && answer.get(..2) == sent.get(..2)
        && answer[2] & 0x80 != 0
        && u16_at(answer, 4) == Some(1)
        && same_name
        && answer[end..end + 4] == sent[end..end + 4]
}

/// A REFUSED response: the query's header and question, no records.
pub fn refusal(packet: &[u8]) -> Vec<u8> {
    let mut out = packet.to_vec();
    if out.len() < HEADER {
        return out;
    }
    out[2] = (out[2] & 0x01) | 0x80; // QR=1, keep RD, clear opcode, AA and TC
    out[3] = 0x05; // RA=0, Z=0, RCODE=5
    out[6..HEADER].fill(0); // no answer, authority or additional records
    out
}

/// An empty NOERROR answer to a query [`parse_query`] read: its header and question.
pub fn empty_answer(packet: &[u8]) -> Vec<u8> {
    let end = read_qname(packet).map_or(packet.len(), |(_, end)| (end + 4).min(packet.len()));
    let mut out = refusal(&packet[..end]);
    if let Some(flags) = out.get_mut(3) {
        *flags = 0x80; // RA=1, RCODE=0
    }
    out
}

fn push_name(out: &mut Vec<u8>, labels: &[&[u8]]) {
    for label in labels {
        out.push(u8::try_from(label.len()).unwrap_or(0));
        out.extend_from_slice(label);
    }
    out.push(0);
}

/// Types whose data holds names that may be compressed: how many bytes stand before them, and how many names.
fn names_in_data(kind: u16) -> Option<(usize, usize)> {
    match kind {
        2 | 5 | 12 => Some((0, 1)), // NS, CNAME, PTR
        15 => Some((2, 1)),         // MX
        6 => Some((0, 2)),          // SOA
        _ => None,
    }
}

/// An upstream answer with the A and AAAA records `ok` refuses left out, and no SVCB or HTTPS record (they carry
/// address hints). An owner that is the question's name is written as a pointer to it, other names whole; the authority
/// and additional sections are dropped. An answer with nothing left out keeps the resolver's own bytes. When a
/// rewritten answer is larger than `limit` bytes, records are left off the end and the truncated flag is set. `None`
/// when the answer cannot be read. Each address is judged once.
pub fn filter_answer(
    answer: &[u8],
    ok: &mut dyn FnMut(IpAddr) -> bool,
    limit: usize,
) -> Option<Vec<u8>> {
    if u16_at(answer, 4)? != 1 {
        return None;
    }
    let (question, question_end) = read_name(answer, HEADER)?;
    let records_at = question_end + 4;
    let mut out = answer.get(..HEADER)?.to_vec();
    out.extend_from_slice(answer.get(HEADER..records_at)?);
    let mut judged = HashMap::new();
    let (mut left_out, mut cut, mut kept) = (false, false, 0_u16);
    let mut at = records_at;
    let mut record = Vec::new();
    for _ in 0..u16_at(answer, 6)? {
        let (owner, owner_end) = read_name(answer, at)?;
        let kind = u16_at(answer, owner_end)?;
        let len = usize::from(u16_at(answer, owner_end + 8)?);
        let data = owner_end + 10;
        let bytes = answer.get(data..data + len)?;
        at = data + len;
        let address = match (kind, len) {
            (64 | 65, _) => {
                left_out = true;
                continue;
            }
            (1, 4) => Some(IpAddr::from(Ipv4Addr::from(
                <[u8; 4]>::try_from(bytes).ok()?,
            ))),
            (28, 16) => Some(IpAddr::from(Ipv6Addr::from(
                <[u8; 16]>::try_from(bytes).ok()?,
            ))),
            (1 | 28, _) => return None,
            _ => None,
        };
        if let Some(address) = address
            && !*judged.entry(address).or_insert_with(|| ok(address))
        {
            left_out = true;
            continue;
        }
        record.clear();
        if owner.len() == question.len()
            && owner
                .iter()
                .zip(&question)
                .all(|(a, b)| a.eq_ignore_ascii_case(b))
        {
            record.extend([0xc0, 12]);
        } else {
            push_name(&mut record, &owner);
        }
        record.extend_from_slice(answer.get(owner_end..owner_end + 8)?);
        let length_at = record.len();
        record.extend([0, 0]);
        if let Some((before, names)) = names_in_data(kind) {
            record.extend_from_slice(bytes.get(..before)?);
            let mut p = data + before;
            for _ in 0..names {
                let (name, end) = read_name(answer, p)?;
                push_name(&mut record, &name);
                p = end;
            }
            record.extend_from_slice(answer.get(p..at).unwrap_or_default());
        } else {
            record.extend_from_slice(bytes);
        }
        let length = u16::try_from(record.len() - length_at - 2).ok()?;
        record[length_at..length_at + 2].copy_from_slice(&length.to_be_bytes());
        cut = cut || out.len() + record.len() > limit;
        if !cut {
            out.extend_from_slice(&record);
            kept += 1;
        }
    }
    // Nothing left out: the resolver's own bytes up to the end of the answers (its pointers only point back).
    if left_out {
        if cut {
            out[2] |= 0x02; // TC
        }
        out[6..8].copy_from_slice(&kept.to_be_bytes());
    } else {
        out.clear();
        out.extend_from_slice(answer.get(..at)?);
    }
    out[8..HEADER].fill(0);
    Some(out)
}
