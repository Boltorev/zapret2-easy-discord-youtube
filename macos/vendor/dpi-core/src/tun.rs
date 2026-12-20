//! Stage 4 native TUN dataplane (first canary).
//!
//! smoltcp/netstack-smoltcp owns packet/TCP/UDP handling; this module only
//! moves frames between the TUN fd and the existing native SOCKS/desync path.

#[cfg(target_os = "android")]
fn alog(msg: &str) {
    use std::ffi::CString;
    extern "C" {
        fn __android_log_write(prio: i32, tag: *const std::os::raw::c_char, text: *const std::os::raw::c_char) -> i32;
    }
    let tag = CString::new("dpi-tun").unwrap();
    let msg = CString::new(msg).unwrap();
    unsafe { __android_log_write(4, tag.as_ptr(), msg.as_ptr()); }
}

#[cfg(not(target_os = "android"))]
#[allow(dead_code)]
fn alog(_msg: &str) {}

#[cfg(unix)]
pub fn run(fd: i32, socks_port: u16) -> std::io::Result<()> {
    use std::os::fd::FromRawFd;

    // JNI/app still owns the ParcelFileDescriptor; duplicate before tokio owns
    // this File so stop() can close the original.
    alog(&format!("run start fd={fd}"));
    let dup = unsafe { libc::dup(fd) };
    if dup < 0 {
        alog(&format!("dup failed: {}", std::io::Error::last_os_error()));
        return Err(std::io::Error::last_os_error());
    }
    alog(&format!("dup fd={dup}"));
    let file = unsafe { std::fs::File::from_raw_fd(dup) };
    set_nonblocking(&file)?;

    alog("building runtime");
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    rt.block_on(async move { run_async(file, socks_port).await })
}

#[cfg(not(unix))]
pub fn run(_fd: i32, _socks_port: u16) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "native TUN is Unix-only",
    ))
}

#[cfg(unix)]
fn set_nonblocking(file: &std::fs::File) -> std::io::Result<()> {
    use std::os::fd::AsRawFd;
    let fd = file.as_raw_fd();
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 {
        return Err(std::io::Error::last_os_error());
    }
    if unsafe { libc::fcntl(fd, libc::F_SETFL, flags & !libc::O_NONBLOCK) } < 0 {
        return Err(std::io::Error::last_os_error());
    }
    let after = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    alog(&format!("fd flags before={flags:#x} after={after:#x}"));
    Ok(())
}

#[cfg(unix)]
async fn run_async(file: std::fs::File, socks_port: u16) -> std::io::Result<()> {
    use futures::{SinkExt, StreamExt};
    use netstack_smoltcp::{StackBuilder, TcpListener};

    alog(&format!("run_async enter socks_port={socks_port}"));
    alog("netstack build: tcp=true udp=true mtu=1500 ipv4+ipv6 stack");
    let (stack, runner, udp_socket, tcp_listener) = StackBuilder::default()
        .enable_tcp(true)
        .enable_udp(true)
        .mtu(1500)
        .build()?;
    let Some(runner) = runner else {
        return Err(std::io::Error::other("netstack runner missing"));
    };
    tokio::spawn(runner);
    let (mut stack_sink, mut stack_stream) = stack.split();
    let tcp_listener: TcpListener = tcp_listener
        .ok_or_else(|| std::io::Error::other("tcp listener missing"))?;
    let udp_socket = udp_socket
        .ok_or_else(|| std::io::Error::other("udp socket missing"))?;

    // TUN read/write use blocking threads deliberately: the Android TUN fd is
    // a character device, and AsyncFd<File> readiness was not delivered.
    let read_file = file.try_clone()?;
    let mut write_file = file;
    let (pkt_tx, mut pkt_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(256);
    std::thread::spawn(move || {
        use std::os::fd::AsRawFd;
        let fd = read_file.as_raw_fd();
        alog(&format!("reader thread start fd={fd}"));
        let mut buf = vec![0u8; 65535];
        loop {
            let mut pfd = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            let rc = unsafe { libc::poll(&mut pfd, 1, -1) };
            if rc < 0 {
                let e = std::io::Error::last_os_error();
                if e.kind() == std::io::ErrorKind::Interrupted { continue; }
                alog(&format!("poll err {e}")); break;
            }
            alog(&format!("poll revents={:#x}", pfd.revents));
            if pfd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
                alog(&format!("poll terminal revents={:#x}", pfd.revents)); break;
            }
            let n = unsafe { libc::read(fd, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) };
            if n < 0 {
                let e = std::io::Error::last_os_error();
                if e.kind() == std::io::ErrorKind::Interrupted { continue; }
                alog(&format!("read err {e}")); break;
            }
            if n == 0 { alog("read eof"); break; }
            let n = n as usize;
            let ver = buf.first().map(|b| b >> 4).unwrap_or(0);
            let proto = if ver == 4 && n > 9 { buf[9] } else { 0 };
            let dst = if ver == 4 && n >= 20 {
                format!("{}.{}.{}.{}", buf[16], buf[17], buf[18], buf[19])
            } else { "?".into() };
            let hex: String = buf[..n.min(64)].iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join("");
            alog(&format!("read {n} bytes v{ver} proto={proto} dst={dst} hdr={hex}"));
            let pkt = buf[..n].to_vec();
            if pkt_tx.blocking_send(pkt).is_err() { break; }
        }
    });
    tokio::spawn(async move {
        while let Some(pkt) = pkt_rx.recv().await {
            if stack_sink.send(pkt).await.is_err() { break; }
        }
    });

    let (out_tx, out_rx) = std::sync::mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        use std::io::Write;
        while let Ok(pkt) = out_rx.recv() {
            if let Err(e) = write_file.write_all(&pkt) {
                alog(&format!("write err {e}"));
                break;
            }
        }
    });
    let out_tx = std::sync::Arc::new(std::sync::Mutex::new(out_tx));
    let out_for_stack = out_tx.clone();
    tokio::spawn(async move {
        while let Some(pkt) = stack_stream.next().await {
            let Ok(pkt) = pkt else { continue; };
            let Ok(tx) = out_for_stack.lock() else { break; };
            if tx.send(pkt).is_err() { break; }
        }
    });

    // TCP: netstack stream -> existing native SOCKS path.
    tokio::spawn(async move {
        let tcp_listener = tcp_listener;
        futures::pin_mut!(tcp_listener);
        while let Some((stream, _local, remote)) = tcp_listener.next().await {
            alog(&format!("tcp accept {remote}"));
            tokio::spawn(handle_tcp(stream, remote, socks_port));
        }
    });

    // UDP: first canary forwards protected datagrams directly and counts
    // unsupported cases; it does not yet route through serve_udp_associate.
    let (mut udp_read, mut udp_write) = udp_socket.split();
    let (udp_tx, mut udp_rx) = tokio::sync::mpsc::channel(256);
    tokio::spawn(async move {
        while let Some(msg) = udp_rx.recv().await {
            if udp_write.send(msg).await.is_err() {
                break;
            }
        }
    });
    tokio::spawn(async move {
        while let Some((payload, local, remote)) = udp_read.next().await {
            let tx = udp_tx.clone();
            tokio::spawn(async move {
                let bind = if remote.is_ipv6() {
                    "[::]:0"
                } else {
                    "0.0.0.0:0"
                };
                let Ok(sock) = tokio::net::UdpSocket::bind(bind).await else {
                    return;
                };
                #[cfg(unix)]
                {
                    use std::os::fd::AsRawFd;
                    let _ = crate::server::protect_raw_fd(sock.as_raw_fd());
                }
                if sock.send_to(&payload, remote).await.is_err() {
                    return;
                }
                let mut buf = vec![0u8; 65535];
                let Ok(Ok((n, _))) = tokio::time::timeout(
                    std::time::Duration::from_secs(5),
                    sock.recv_from(&mut buf),
                )
                .await
                else {
                    return;
                };
                buf.truncate(n);
                let _ = tx.send((buf, local, remote)).await;
            });
        }
    });

    Ok(())
}

#[cfg(unix)]
async fn handle_tcp(stream: netstack_smoltcp::TcpStream, target: std::net::SocketAddr, socks_port: u16) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    alog(&format!("connect target {target}"));
    let Ok(mut socks) = tokio::net::TcpStream::connect(("127.0.0.1", socks_port)).await else {
        alog(&format!("connect socks failed for {target}"));
        return;
    };
    alog(&format!("connect socks ok for {target}"));
    let _ = socks.write_all(&[5, 1, 0]).await;
    let mut auth = [0u8; 2];
    if socks.read_exact(&mut auth).await.is_err() || auth != [5, 0] {
        alog(&format!("socks auth failed {target}"));
        return;
    }
    let mut req = vec![5u8, 1, 0];
    match target.ip() {
        std::net::IpAddr::V4(ip) => { req.push(1); req.extend_from_slice(&ip.octets()); }
        std::net::IpAddr::V6(ip) => { req.push(4); req.extend_from_slice(&ip.octets()); }
    }
    req.extend_from_slice(&target.port().to_be_bytes());
    let _ = socks.write_all(&req).await;
    let mut head = [0u8; 4];
    if socks.read_exact(&mut head).await.is_err() || head[1] != 0 {
        alog(&format!("socks connect reply failed {target} rep={}", head[1]));
        return;
    }
    let skip = match head[3] {
        1 => 6,
        4 => 18,
        3 => {
            let mut len = [0u8; 1];
            if socks.read_exact(&mut len).await.is_err() { return; }
            len[0] as usize + 2
        }
        _ => 0,
    };
    if skip > 0 {
        let mut rest = vec![0u8; skip];
        let _ = socks.read_exact(&mut rest).await;
    }
    alog(&format!("socks connect ok {target}"));

    let (mut client_r, mut client_w) = tokio::io::split(stream);
    let (mut target_r, mut target_w) = tokio::io::split(socks);
    let mut cbuf = vec![0u8; 65535];
    let mut tbuf = vec![0u8; 65535];
    let mut sent = 0usize;
    let mut received = 0usize;
    loop {
        tokio::select! {
            n = client_r.read(&mut cbuf) => {
                match n {
                    Ok(0) => { alog(&format!("client eof {target} sent={sent}")); break; }
                    Ok(n) => {
                        if sent == 0 { alog(&format!("send first {n} bytes to target {target}")); }
                        if target_w.write_all(&cbuf[..n]).await.is_err() { break; }
                        sent += n;
                    }
                    Err(e) => { alog(&format!("client read err {e} {target}")); break; }
                }
            }
            n = target_r.read(&mut tbuf) => {
                match n {
                    Ok(0) => { alog(&format!("target eof {target} recv={received}")); break; }
                    Ok(n) => {
                        if received == 0 { alog(&format!("recv first {n} bytes from target {target}")); }
                        if client_w.write_all(&tbuf[..n]).await.is_err() { break; }
                        received += n;
                    }
                    Err(e) => { alog(&format!("target read err {e} {target}")); break; }
                }
            }
        }
    }
    alog(&format!("relay done {target} sent={sent} recv={received}"));
}
