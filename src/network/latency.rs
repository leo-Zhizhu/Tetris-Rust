use std::{net::TcpStream, time::Duration};

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(super) fn round_trip_time(stream: &TcpStream) -> Option<Duration> {
    use std::{mem, os::fd::AsRawFd, ptr};

    #[cfg(target_os = "linux")]
    let (option, mut info) = (libc::TCP_INFO, unsafe { mem::zeroed::<libc::tcp_info>() });
    #[cfg(target_os = "macos")]
    let (option, mut info) = (libc::TCP_CONNECTION_INFO, unsafe {
        mem::zeroed::<libc::tcp_connection_info>()
    });

    let mut size = mem::size_of_val(&info) as libc::socklen_t;
    let status = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::IPPROTO_TCP,
            option,
            ptr::from_mut(&mut info).cast(),
            &mut size,
        )
    };
    if status != 0 {
        return None;
    }

    #[cfg(target_os = "linux")]
    return Some(Duration::from_micros(u64::from(info.tcpi_rtt)));
    #[cfg(target_os = "macos")]
    return Some(Duration::from_millis(u64::from(info.tcpi_srtt)));
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(super) fn round_trip_time(_: &TcpStream) -> Option<Duration> {
    None
}
