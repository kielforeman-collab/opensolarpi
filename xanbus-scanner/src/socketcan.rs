//! SocketCAN capture source (Linux). Receive-only: this code opens a
//! raw CAN socket and reads; it contains no send path.
//!
//! Listen-only is an interface property, set before capture:
//!   ip link set can0 up type can bitrate 250000 listen-only on
//! That stops the adapter ACKing frames, so the scanner is electrically
//! invisible on the bus. The CLI prints a reminder; it cannot verify the
//! flag without netlink, so check `ip -details link show can0`.

use crate::frame::Frame;
use crate::source::{CaptureSource, Poll};
use std::ffi::CString;
use std::io;
use std::os::unix::io::RawFd;
use std::time::Duration;

const PF_CAN: libc::c_int = 29;
const CAN_RAW: libc::c_int = 1;
const CAN_EFF_FLAG: u32 = 0x8000_0000;
const CAN_ERR_FLAG: u32 = 0x2000_0000;
const CAN_RTR_FLAG: u32 = 0x4000_0000;

#[repr(C)]
#[derive(Default)]
struct CanFrame {
    can_id: u32,
    len: u8,
    pad: u8,
    res0: u8,
    len8_dlc: u8,
    data: [u8; 8],
}

#[repr(C)]
struct SockaddrCan {
    can_family: libc::sa_family_t,
    can_ifindex: libc::c_int,
    rx_id: u32,
    tx_id: u32,
}

pub struct SocketCanSource {
    fd: RawFd,
    iface: String,
}

impl SocketCanSource {
    pub fn open(iface: &str) -> io::Result<Self> {
        let cname = CString::new(iface)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "bad interface name"))?;
        // SAFETY: plain libc calls with checked return values; fd owned
        // by self and closed in Drop.
        unsafe {
            let ifindex = libc::if_nametoindex(cname.as_ptr());
            if ifindex == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("interface {iface} not found (adapter plugged in? driver loaded?)"),
                ));
            }
            let fd = libc::socket(PF_CAN, libc::SOCK_RAW, CAN_RAW);
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            let addr = SockaddrCan {
                can_family: PF_CAN as libc::sa_family_t,
                can_ifindex: ifindex as libc::c_int,
                rx_id: 0,
                tx_id: 0,
            };
            let rc = libc::bind(
                fd,
                &addr as *const SockaddrCan as *const libc::sockaddr,
                std::mem::size_of::<SockaddrCan>() as libc::socklen_t,
            );
            if rc < 0 {
                let e = io::Error::last_os_error();
                libc::close(fd);
                return Err(e);
            }
            Ok(Self {
                fd,
                iface: iface.to_string(),
            })
        }
    }
}

impl Drop for SocketCanSource {
    fn drop(&mut self) {
        // SAFETY: fd from socket() in open(), closed exactly once here.
        unsafe { libc::close(self.fd) };
    }
}

impl CaptureSource for SocketCanSource {
    fn poll_frame(&mut self, timeout: Duration) -> io::Result<Poll> {
        // Bounded wait so --seconds exits on a quiet bus.
        let mut pfd = libc::pollfd {
            fd: self.fd,
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: pfd valid for the call; timeout clamped to i32 ms.
        let rc = unsafe {
            libc::poll(
                &mut pfd,
                1,
                timeout.as_millis().min(i32::MAX as u128) as i32,
            )
        };
        if rc == 0 {
            return Ok(Poll::Timeout);
        }
        if rc < 0 {
            let e = io::Error::last_os_error();
            if e.kind() == io::ErrorKind::Interrupted {
                return Ok(Poll::Timeout);
            }
            return Err(e);
        }
        loop {
            let mut raw = CanFrame::default();
            // SAFETY: raw is a valid can_frame-sized buffer.
            let n = unsafe {
                libc::read(
                    self.fd,
                    &mut raw as *mut CanFrame as *mut libc::c_void,
                    std::mem::size_of::<CanFrame>(),
                )
            };
            if n < 0 {
                let e = io::Error::last_os_error();
                if e.kind() == io::ErrorKind::Interrupted {
                    return Ok(Poll::Timeout);
                }
                return Err(e);
            }
            if (n as usize) < std::mem::size_of::<CanFrame>() {
                return Ok(Poll::Timeout); // short read
            }
            if raw.can_id & CAN_ERR_FLAG != 0 {
                return Ok(Poll::Timeout); // error frame, not bus traffic
            }
            if raw.can_id & CAN_RTR_FLAG != 0 {
                return Ok(Poll::Timeout); // remote-request frame
            }
            if raw.can_id & CAN_EFF_FLAG == 0 {
                return Ok(Poll::Timeout); // 11-bit frame: not Xanbus
            }
            let id = raw.can_id & 0x1FFF_FFFF;
            let len = (raw.len as usize).min(8);
            let frame = Frame::now(id, raw.data[..len].to_vec())
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
            return Ok(Poll::Frame(frame));
        }
    }

    fn describe(&self) -> String {
        format!("socketcan {} (receive-only)", self.iface)
    }
}
