// Sombra - qué programa escucha en un puerto de este PC. Licencia GPL-3.0-or-later.
//
// AutoFirma: la web dice en el enlace afirma:// en qué puertos de 127.0.0.1 va a escuchar
// AutoFirma. Sin comprobarlo, una web podría poner ahí el puerto de otro programa (una base de
// datos, un servidor de desarrollo...) y llegar a él. Solo se deja pasar si quien escucha en
// ese puerto es de verdad AutoFirma (su programa está en una carpeta "AutoFirma").

/// ¿Escucha AutoFirma en este puerto de 127.0.0.1?
#[cfg(windows)]
pub fn autofirma_listens(port: u16) -> bool {
    listener_pids(port).into_iter().any(|pid| process_path(pid).is_some_and(|p| p.to_lowercase().contains("autofirma")))
}

/// Linux: AutoFirma no se comprueba todavía (se fía del enlace, como antes).
#[cfg(not(windows))]
pub fn autofirma_listens(_port: u16) -> bool {
    true
}

/// Procesos que escuchan en ese puerto (IPv4, en 127.0.0.1 o en todas las direcciones).
#[cfg(windows)]
fn listener_pids(port: u16) -> Vec<u32> {
    use windows::Win32::NetworkManagement::IpHelper::{GetExtendedTcpTable, MIB_TCPROW_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER};
    const AF_INET: u32 = 2;
    let mut out = Vec::new();
    unsafe {
        let mut size = 0u32;
        let _ = GetExtendedTcpTable(None, &mut size, false, AF_INET, TCP_TABLE_OWNER_PID_LISTENER, 0);
        // La tabla puede crecer entre llamadas: margen, y si aun así no cabe (122), otra vez.
        let mut buf = Vec::new();
        let mut ok = false;
        for _ in 0..3 {
            buf = vec![0u8; size as usize + 4096];
            size = buf.len() as u32;
            match GetExtendedTcpTable(Some(buf.as_mut_ptr().cast()), &mut size, false, AF_INET, TCP_TABLE_OWNER_PID_LISTENER, 0) {
                0 => {
                    ok = true;
                    break;
                }
                122 => continue,
                _ => break,
            }
        }
        if !ok || buf.len() < 4 {
            log::warn!("no se puede leer la tabla de puertos de Windows");
            return out;
        }
        let n = u32::from_ne_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
        let row = std::mem::size_of::<MIB_TCPROW_OWNER_PID>();
        for i in 0..n {
            let off = 4 + i * row;
            if off + row > buf.len() {
                break;
            }
            let r: MIB_TCPROW_OWNER_PID = std::ptr::read_unaligned(buf.as_ptr().add(off).cast());
            let p = u16::from_be((r.dwLocalPort & 0xffff) as u16);
            let addr = std::net::Ipv4Addr::from(u32::from_be(r.dwLocalAddr));
            if p == port && (addr.is_loopback() || addr.is_unspecified()) {
                out.push(r.dwOwningPid);
            }
        }
    }
    out
}

#[cfg(windows)]
fn process_path(pid: u32) -> Option<String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let r = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(h);
        r.ok()?;
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

/// ¿Está bloqueada la sesión de Windows (Win+L, pantalla de bloqueo)? En otros sistemas, no se sabe: false.
#[cfg(windows)]
pub fn session_locked() -> bool {
    use windows::Win32::System::RemoteDesktop::{
        WTSFreeMemory, WTSQuerySessionInformationW, WTSSessionInfoEx, WTSINFOEXW, WTS_CURRENT_SESSION, WTS_SESSIONSTATE_LOCK,
    };
    unsafe {
        let mut p = windows::core::PWSTR::null();
        let mut n = 0u32;
        if WTSQuerySessionInformationW(None, WTS_CURRENT_SESSION, WTSSessionInfoEx, &mut p, &mut n).is_err() || p.is_null() {
            return false;
        }
        let locked = if n as usize >= std::mem::size_of::<WTSINFOEXW>() {
            let info = std::ptr::read_unaligned(p.0 as *const WTSINFOEXW);
            info.Level == 1 && info.Data.WTSInfoExLevel1.SessionFlags as u32 == WTS_SESSIONSTATE_LOCK
        } else {
            false
        };
        WTSFreeMemory(p.0.cast());
        locked
    }
}

#[cfg(not(windows))]
pub fn session_locked() -> bool {
    false
}

/// Direcciones de este PC (todas sus tarjetas de red), guardadas 15 s. Sirven para que una
/// web no llegue a tu red por la dirección IPv6 «de internet» del PC o de otro aparato de casa
/// (misma red /64), que no empiezan como las direcciones locales de siempre.
pub fn own_addrs() -> Vec<std::net::IpAddr> {
    use parking_lot::Mutex;
    use std::time::{Duration, Instant};
    static CACHE: Mutex<Option<(Instant, Vec<std::net::IpAddr>)>> = Mutex::new(None);
    let mut g = CACHE.lock();
    if let Some((t, v)) = g.as_ref() {
        if t.elapsed() < Duration::from_secs(15) {
            return v.clone();
        }
    }
    let v = read_own_addrs();
    *g = Some((Instant::now(), v.clone()));
    v
}

/// ¿Es esta dirección de este PC o de su misma red IPv6 (/64)?
pub fn is_own_network(ip: std::net::IpAddr) -> bool {
    let own = own_addrs();
    match ip {
        std::net::IpAddr::V4(_) => own.contains(&ip),
        std::net::IpAddr::V6(v6) => own.iter().any(|a| match a {
            // Solo las globales (2000::/3): las demás ya son locales por sí mismas.
            std::net::IpAddr::V6(o) if (o.segments()[0] & 0xe000) == 0x2000 => o.segments()[..4] == v6.segments()[..4],
            _ => *a == ip,
        }),
    }
}

#[cfg(windows)]
fn read_own_addrs() -> Vec<std::net::IpAddr> {
    use windows::Win32::NetworkManagement::IpHelper::{
        GetAdaptersAddresses, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH,
    };
    const AF_UNSPEC: u32 = 0;
    let mut out = Vec::new();
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    unsafe {
        let mut size = 16 * 1024u32;
        let mut buf: Vec<u64> = Vec::new();
        for _ in 0..3 {
            buf = vec![0u64; size as usize / 8 + 1];
            let r = GetAdaptersAddresses(AF_UNSPEC, flags, None, Some(buf.as_mut_ptr().cast()), &mut size);
            if r == 0 {
                break;
            }
            if r != 111 {
                // ERROR_BUFFER_OVERFLOW = 111: se reintenta con el tamaño que pide.
                return out;
            }
        }
        let mut a = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
        while !a.is_null() {
            let mut u = (*a).FirstUnicastAddress;
            while !u.is_null() {
                let sa = (*u).Address.lpSockaddr as *const u8;
                let len = (*u).Address.iSockaddrLength as usize;
                if !sa.is_null() && len >= 8 {
                    let fam = u16::from_ne_bytes([*sa, *sa.add(1)]);
                    if fam == 2 && len >= 8 {
                        out.push(std::net::IpAddr::from([*sa.add(4), *sa.add(5), *sa.add(6), *sa.add(7)]));
                    } else if fam == 23 && len >= 24 {
                        let mut b = [0u8; 16];
                        std::ptr::copy_nonoverlapping(sa.add(8), b.as_mut_ptr(), 16);
                        out.push(std::net::IpAddr::from(b));
                    }
                }
                u = (*u).Next;
            }
            a = (*a).Next;
        }
    }
    out
}

/// Linux: todavía no (solo las direcciones locales de siempre).
#[cfg(not(windows))]
fn read_own_addrs() -> Vec<std::net::IpAddr> {
    Vec::new()
}
