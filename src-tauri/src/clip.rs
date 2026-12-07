// Sombra - copiar contraseñas al portapapeles sin que queden guardadas. Licencia GPL-3.0-or-later.
//
// Windows guarda lo que copias en el historial (Win+V) y, si está activado, lo sube a la nube.
// Las contraseñas se copian con las marcas que piden a Windows no guardarlas ni subirlas, y se
// borran a los 30 s solo si siguen siendo lo último copiado (si copias otra cosa, no se toca).

#[cfg(windows)]
pub fn copy_secret(text: &str) -> Result<(), String> {
    use windows::Win32::Foundation::{GlobalFree, HANDLE};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardSequenceNumber, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    use zeroize::Zeroize;

    const CF_UNICODETEXT: u32 = 13;
    unsafe fn put(fmt: u32, bytes: &[u8]) -> windows::core::Result<()> {
        unsafe {
            let h = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1))?;
            let p = GlobalLock(h) as *mut u8;
            if p.is_null() {
                let e = windows::core::Error::from_thread();
                let _ = GlobalFree(Some(h));
                return Err(e);
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
            let _ = GlobalUnlock(h);
            // Si Windows acepta los datos, la memoria pasa a ser suya; si no, se libera aquí.
            if let Err(e) = SetClipboardData(fmt, Some(HANDLE(h.0))) {
                let _ = GlobalFree(Some(h));
                return Err(e);
            }
            Ok(())
        }
    }
    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    let mut data: Vec<u8> = wide(text).iter().flat_map(|c| c.to_le_bytes()).collect();
    let r = unsafe {
        // Otro programa puede tener el portapapeles abierto un momento: se reintenta.
        let mut opened = false;
        for _ in 0..10 {
            if OpenClipboard(None).is_ok() {
                opened = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        if !opened {
            data.zeroize();
            return Err("clipBusy".into());
        }
        let r = (|| -> windows::core::Result<()> {
            EmptyClipboard()?;
            // Primero las marcas: si Windows no las acepta, la contraseña no se copia.
            let zero = 0u32.to_le_bytes();
            for name in ["ExcludeClipboardContentFromMonitorProcessing", "CanIncludeInClipboardHistory", "CanUploadToCloudClipboard"] {
                let w = wide(name);
                let f = RegisterClipboardFormatW(windows::core::PCWSTR(w.as_ptr()));
                if f == 0 {
                    return Err(windows::core::Error::from_thread());
                }
                put(f, &zero)?;
            }
            put(CF_UNICODETEXT, &data)?;
            Ok(())
        })();
        let _ = CloseClipboard();
        r
    };
    data.zeroize();
    r.map_err(|e| e.to_string())?;
    let seq = unsafe { GetClipboardSequenceNumber() };
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(30));
        // Si otro programa tiene el portapapeles abierto en ese momento, se reintenta un poco.
        for _ in 0..20 {
            unsafe {
                if GetClipboardSequenceNumber() != seq {
                    return;
                }
                if OpenClipboard(None).is_ok() {
                    let _ = EmptyClipboard();
                    let _ = CloseClipboard();
                    return;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        log::warn!("no se pudo vaciar el portapapeles a los 30 s");
    });
    Ok(())
}

/// Fuera de Windows lo hace la interfaz (navigator.clipboard).
#[cfg(not(windows))]
pub fn copy_secret(_text: &str) -> Result<(), String> {
    Err("unsupported".into())
}
