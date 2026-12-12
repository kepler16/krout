//! Just enough of the DNS wire format to answer a single question.

pub(super) const HEADER_LEN: usize = 12;
pub(super) const TYPE_A: u16 = 1;
pub(super) const TYPE_AAAA: u16 = 28;
pub(super) const TYPE_ANY: u16 = 255;
pub(super) const CLASS_IN: u16 = 1;
pub(super) const RCODE_FORMERR: u16 = 1;
pub(super) const RCODE_SERVFAIL: u16 = 2;
pub(super) const RCODE_NOTIMP: u16 = 4;
pub(super) const RCODE_REFUSED: u16 = 5;
pub(super) const ANSWER_TTL: u32 = 60;

pub(super) struct Query {
    pub(super) name: String,
    pub(super) qtype: u16,
    pub(super) qclass: u16,
    pub(super) question_end: usize,
}

pub(super) enum ParseError {
    Ignore,
    Rcode(u16),
}

pub(super) fn read_u16(packet: &[u8], offset: usize) -> u16 {
    u16::from_be_bytes([packet[offset], packet[offset + 1]])
}

pub(super) fn parse_query(packet: &[u8]) -> Result<Query, ParseError> {
    if packet.len() < HEADER_LEN {
        return Err(ParseError::Ignore);
    }
    let flags = read_u16(packet, 2);
    if flags & 0x8000 != 0 {
        return Err(ParseError::Ignore);
    }
    if (flags >> 11) & 0xF != 0 {
        return Err(ParseError::Rcode(RCODE_NOTIMP));
    }
    if read_u16(packet, 4) != 1 {
        return Err(ParseError::Rcode(RCODE_FORMERR));
    }

    let mut offset = HEADER_LEN;
    let mut name = String::new();
    loop {
        let length = *packet.get(offset).ok_or(ParseError::Rcode(RCODE_FORMERR))? as usize;
        offset += 1;
        if length == 0 {
            break;
        }
        if length & 0xC0 != 0 {
            return Err(ParseError::Rcode(RCODE_FORMERR));
        }
        let label = packet
            .get(offset..offset + length)
            .ok_or(ParseError::Rcode(RCODE_FORMERR))?;
        if !name.is_empty() {
            name.push('.');
        }
        name.extend(label.iter().map(|byte| byte.to_ascii_lowercase() as char));
        offset += length;
        if name.len() > 255 {
            return Err(ParseError::Rcode(RCODE_FORMERR));
        }
    }
    if packet.len() < offset + 4 {
        return Err(ParseError::Rcode(RCODE_FORMERR));
    }
    Ok(Query {
        name,
        qtype: read_u16(packet, offset),
        qclass: read_u16(packet, offset + 2),
        question_end: offset + 4,
    })
}

pub(super) fn header_only_reply(packet: &[u8], rcode: u16) -> Vec<u8> {
    let flags = read_u16(packet, 2);
    let reply_flags = 0x8000 | (flags & 0x7900) | 0x0080 | rcode;
    let mut reply = Vec::with_capacity(HEADER_LEN);
    reply.extend_from_slice(&packet[..2]);
    reply.extend_from_slice(&reply_flags.to_be_bytes());
    reply.extend_from_slice(&[0; 8]);
    reply
}

pub(super) fn reply(
    packet: &[u8],
    query: &Query,
    rcode: u16,
    authoritative: bool,
    answers: &[(u16, Vec<u8>)],
) -> Vec<u8> {
    let flags = read_u16(packet, 2);
    let mut reply_flags = 0x8000 | (flags & 0x7900) | 0x0080 | rcode;
    if authoritative {
        reply_flags |= 0x0400;
    }
    let mut reply = Vec::with_capacity(query.question_end + answers.len() * 28);
    reply.extend_from_slice(&packet[..2]);
    reply.extend_from_slice(&reply_flags.to_be_bytes());
    reply.extend_from_slice(&1u16.to_be_bytes());
    reply.extend_from_slice(&(answers.len() as u16).to_be_bytes());
    reply.extend_from_slice(&[0; 4]);
    reply.extend_from_slice(&packet[HEADER_LEN..query.question_end]);
    for (rtype, rdata) in answers {
        // A compression pointer to the question name at offset 12.
        reply.extend_from_slice(&[0xC0, 0x0C]);
        reply.extend_from_slice(&rtype.to_be_bytes());
        reply.extend_from_slice(&CLASS_IN.to_be_bytes());
        reply.extend_from_slice(&ANSWER_TTL.to_be_bytes());
        reply.extend_from_slice(&(rdata.len() as u16).to_be_bytes());
        reply.extend_from_slice(rdata);
    }
    reply
}

pub(super) fn servfail(packet: &[u8]) -> Vec<u8> {
    match parse_query(packet) {
        Ok(query) => reply(packet, &query, RCODE_SERVFAIL, false, &[]),
        Err(_) => header_only_reply(packet, RCODE_SERVFAIL),
    }
}
