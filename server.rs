//! Server-Status per Minecraft "Server List Ping" (ohne SRV-Auflösung).

use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use serde::Serialize;
use serde_json::Value;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::timeout,
};

#[derive(Serialize)]
pub struct ServerStatus {
    pub online: bool,
    pub players_online: u64,
    pub players_max: u64,
    pub motd: String,
    pub latency_ms: u64,
}

fn put_varint(buf: &mut Vec<u8>, mut v: u32) {
    loop {
        let mut b = (v & 0x7f) as u8;
        v >>= 7;
        if v != 0 {
            b |= 0x80;
        }
        buf.push(b);
        if v == 0 {
            break;
        }
    }
}

async fn read_varint(s: &mut TcpStream) -> Result<u32> {
    let mut out = 0u32;
    for i in 0..5 {
        let b = s.read_u8().await?;
        out |= ((b & 0x7f) as u32) << (7 * i);
        if b & 0x80 == 0 {
            return Ok(out);
        }
    }
    bail!("VarInt zu lang")
}

fn flatten_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Object(o) => {
            let mut out = o
                .get("text")
                .and_then(|t| t.as_str())
                .unwrap_or("")
                .to_string();
            if let Some(extra) = o.get("extra").and_then(|e| e.as_array()) {
                for e in extra {
                    out.push_str(&flatten_text(e));
                }
            }
            out
        }
        Value::Array(a) => a.iter().map(flatten_text).collect(),
        _ => String::new(),
    }
}

fn strip_formatting(s: &str) -> String {
    let mut out = String::new();
    let mut skip = false;
    for c in s.chars() {
        if skip {
            skip = false;
            continue;
        }
        if c == '§' {
            skip = true;
            continue;
        }
        out.push(c);
    }
    out.trim().to_string()
}

async fn ping_inner(address: &str) -> Result<ServerStatus> {
    let (host, port) = match address.rsplit_once(':') {
        Some((h, p)) if p.parse::<u16>().is_ok() => (h.to_string(), p.parse::<u16>()?),
        _ => (address.to_string(), 25565u16),
    };

    let started = Instant::now();
    let mut s = TcpStream::connect((host.as_str(), port)).await?;

    // Handshake
    let mut hs = Vec::new();
    put_varint(&mut hs, 0x00);
    put_varint(&mut hs, 767);
    put_varint(&mut hs, host.len() as u32);
    hs.extend_from_slice(host.as_bytes());
    hs.extend_from_slice(&port.to_be_bytes());
    put_varint(&mut hs, 1);
    let mut packet = Vec::new();
    put_varint(&mut packet, hs.len() as u32);
    packet.extend_from_slice(&hs);
    // Status-Request
    packet.extend_from_slice(&[0x01, 0x00]);
    s.write_all(&packet).await?;

    // Antwort
    let len = read_varint(&mut s).await?;
    if len == 0 || len > 4 * 1024 * 1024 {
        bail!("Ungültige Antwortlänge");
    }
    let mut body = vec![0u8; len as usize];
    s.read_exact(&mut body).await?;
    let latency_ms = started.elapsed().as_millis() as u64;

    // body: PacketId (VarInt) + String (VarInt-Länge + UTF-8)
    let mut i = 0usize;
    let mut next_varint = |buf: &[u8], i: &mut usize| -> Result<u32> {
        let mut out = 0u32;
        for n in 0..5 {
            let b = *buf.get(*i).ok_or_else(|| anyhow!("Antwort zu kurz"))?;
            *i += 1;
            out |= ((b & 0x7f) as u32) << (7 * n);
            if b & 0x80 == 0 {
                return Ok(out);
            }
        }
        bail!("VarInt zu lang")
    };
    let _packet_id = next_varint(&body, &mut i)?;
    let str_len = next_varint(&body, &mut i)? as usize;
    let json_bytes = body
        .get(i..i + str_len)
        .ok_or_else(|| anyhow!("Antwort unvollständig"))?;
    let v: Value = serde_json::from_slice(json_bytes)?;

    Ok(ServerStatus {
        online: true,
        players_online: v["players"]["online"].as_u64().unwrap_or(0),
        players_max: v["players"]["max"].as_u64().unwrap_or(0),
        motd: strip_formatting(&flatten_text(&v["description"])),
        latency_ms,
    })
}

pub async fn ping(address: &str) -> ServerStatus {
    match timeout(Duration::from_secs(5), ping_inner(address)).await {
        Ok(Ok(s)) => s,
        _ => ServerStatus {
            online: false,
            players_online: 0,
            players_max: 0,
            motd: String::new(),
            latency_ms: 0,
        },
    }
}
