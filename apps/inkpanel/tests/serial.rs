// SPDX-License-Identifier: Apache-2.0
use embedded_storage::nor_flash::{ErrorType, NorFlash, ReadNorFlash};
use inkpanel::serial::*;
use inkplate_config_storage::Store;
struct Flash([u8; 8192]);
impl ErrorType for Flash {
    type Error = core::convert::Infallible;
}
impl ReadNorFlash for Flash {
    const READ_SIZE: usize = 1;
    fn read(&mut self, offset: u32, buf: &mut [u8]) -> Result<(), Self::Error> {
        buf.copy_from_slice(&self.0[offset as usize..][..buf.len()]);
        Ok(())
    }
    fn capacity(&self) -> usize {
        8192
    }
}
impl NorFlash for Flash {
    const WRITE_SIZE: usize = 4;
    const ERASE_SIZE: usize = 4096;
    fn write(&mut self, offset: u32, buf: &[u8]) -> Result<(), Self::Error> {
        for (byte, v) in self.0[offset as usize..].iter_mut().zip(buf) {
            *byte &= v;
        }
        Ok(())
    }
    fn erase(&mut self, start: u32, end: u32) -> Result<(), Self::Error> {
        self.0[start as usize..end as usize].fill(255);
        Ok(())
    }
}
fn request(s: &mut Session, f: &mut Store<Flash>, cmd: &str) -> Reply {
    for b in cmd.bytes() {
        assert!(s.byte(1, b, f).is_none());
    }
    s.byte(1, b'\n', f).unwrap()
}

#[test]
fn provision_keep_replace_clear_verify_reset() {
    let mut store = Store::new(Flash([255; 8192])).unwrap();
    let mut s = Session::new(0);
    let mut send = |cmd: &str| request(&mut s, &mut store, cmd);
    assert!(send("IP1\tREAD").contains("LOCKED"));
    assert!(send("IP1\tENTER").contains("Inkpanel"));
    assert!(send("IP1\tREAD").contains("EMPTY"));
    let fields = "wifi\t1\thttps://host/image\tdesk\t1\t0\t360\t60";
    let save = format!("IP1\tSAVE\t{fields}\t");
    for bad in [
        "keep\t",
        "replace\tshort",
        "replace\tsecretvalue\tbad",
        "clear\tx",
    ] {
        assert!(send(&format!("{save}{bad}")).contains("INVALID"));
    }
    assert_eq!(send(&format!("{save}replace\tsecretvalue")), "IP1\tOK\n");
    assert_eq!(send(&format!("{save}keep\t")), "IP1\tOK\n");
    assert_eq!(send("IP1\tREAD").as_str(), format!("IP1\tDATA\t{fields}\n"));
    assert!(send("IP1\tRESET").contains("ERR"));
    assert_eq!(store.load().unwrap().unwrap().password, "secretvalue");
    assert_eq!(
        request(
            &mut s,
            &mut store,
            &format!("{}clear\t", save.replace("wifi\t1", "wifi\t0"))
        ),
        "IP1\tOK\n"
    );
    assert!(store.load().unwrap().unwrap().password.is_empty());
    assert_eq!(
        request(&mut s, &mut store, "IP1\tRESET\tERASE"),
        "IP1\tOK\n"
    );
    assert!(store.load().unwrap().is_none());
    assert!(request(&mut s, &mut store, "IP1\tUPDATE").contains("INVALID"));
}

#[test]
fn bounded_entry_fragments_and_exit() {
    let mut f = Store::new(Flash([255; 8192])).unwrap();
    let mut s = Session::new(0);
    assert_eq!(s.poll(10000), Exit::Normal);
    assert!(s.byte(10001, b'\n', &mut f).is_none());
    let mut s = Session::new(0);
    assert!(request(&mut s, &mut f, &("a".repeat(769) + "IP1\tENTER")).contains("FRAME"));
    assert!(s.byte(1, b'I', &mut f).is_none());
    assert!(s.byte(2001, b'\n', &mut f).unwrap().contains("FRAME"));
    request(&mut s, &mut f, "IP1\tENTER");
    assert_eq!(s.poll(120001), Exit::Normal);
    let mut s = Session::new(0);
    request(&mut s, &mut f, "IP1\tENTER");
    request(&mut s, &mut f, "IP1\tEXIT");
    assert_eq!(s.poll(2), Exit::Normal);
}

#[test]
fn multiple_times_are_strict_and_reversible() {
    let mut store = Store::new(Flash([255; 8192])).unwrap();
    let mut s = Session::new(0);
    let mut send = |cmd: &str| request(&mut s, &mut store, cmd);
    send("IP1\tENTER");
    let prefix = "wifi\t0\thttps://host/image\tdesk\t1";
    let fields = format!("{prefix}\t2\t360\t60\t00:00,06:05,23:59");
    assert_eq!(send(&format!("IP1\tSAVE\t{fields}\tclear\t")), "IP1\tOK\n");
    for bad in [
        "",
        "9:00",
        "24:00",
        "00:60",
        "01:00,01:00",
        "17:00,03:00",
        "00:00,",
        "00:00,01:00,02:00,03:00,04:00,05:00,06:00,07:00,08:00,09:00,10:00,11:00,12:00",
    ] {
        assert!(
            send(&format!("IP1\tSAVE\t{prefix}\t2\t360\t60\t{bad}\tkeep\t")).contains("INVALID")
        );
    }
    assert_eq!(send("IP1\tREAD").as_str(), format!("IP1\tDATA\t{fields}\n"));
    let daily = format!("{prefix}\t0\t360\t60");
    assert_eq!(send(&format!("IP1\tSAVE\t{daily}\tkeep\t")), "IP1\tOK\n");
    assert_eq!(send("IP1\tREAD").as_str(), format!("IP1\tDATA\t{daily}\n"));
}
