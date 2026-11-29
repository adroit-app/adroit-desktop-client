use super::*;
#[cfg(unix)]
use crate::Starter;
use adroit_link::{Accepted, Pairing, PeerFile, Server};

/// The pairing of a server listening on loopback, and its address.
async fn server() -> (
    tempfile::TempDir,
    Arc<Pairing>,
    String,
    tokio::task::JoinHandle<()>,
) {
    let dir = tempfile::tempdir().unwrap();
    let peers = Arc::new(PeerFile::open(dir.path().join("peers.json")).unwrap());
    let server = Arc::new(Server::new(Identity::generate(), peers));
    let pairing = server.pairing().clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let listening = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let server = server.clone();
            tokio::spawn(async move {
                let (read, write) = adroit_link::byte_stream(stream);
                if let Ok(Accepted::Link(mut connection)) = server
                    .accept(read, write, adroit_link::Origin::Elsewhere)
                    .await
                {
                    while connection.accept().await.is_some() {}
                }
            });
        }
    });
    (dir, pairing, address, listening)
}

async fn asked(pairing: &Pairing) -> adroit_link::Request {
    for _ in 0..1000 {
        if let Some(request) = pairing.requests().pop() {
            return request;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("no request arrived");
}

#[tokio::test]
async fn pairing_waits_for_the_work_machine_and_asks_again_after_a_wrong_code() {
    let (_dir, pairing, address, listening) = server().await;
    let client = Identity::generate();
    let (steps, mut heard) = tokio::sync::mpsc::unbounded_channel();
    let pairing_task = {
        let address = address.clone();
        tokio::spawn(async move {
            pair_as(&client, &address, "laptop", |step| {
                let _ = steps.send(step);
            })
            .await
        })
    };
    assert_eq!(heard.recv().await, Some(PairingStep::NotAccepting));
    pairing.open(Duration::from_secs(60));
    let Some(PairingStep::Shown { code: first }) = heard.recv().await else {
        panic!("no code was shown");
    };
    let request = asked(&pairing).await;
    assert_eq!(request.name, "laptop");
    let wrong = if first == "000-000" {
        "111-111"
    } else {
        "000-000"
    };
    assert!(
        pairing
            .approve(request.id, wrong.parse().unwrap())
            .await
            .is_err()
    );
    assert_eq!(heard.recv().await, Some(PairingStep::Mismatched));
    let Some(PairingStep::Shown { code: second }) = heard.recv().await else {
        panic!("no new code was shown");
    };
    let request = asked(&pairing).await;
    pairing
        .approve(request.id, second.parse().unwrap())
        .await
        .unwrap();
    let target = pairing_task.await.unwrap().unwrap();
    assert!(matches!(target, Target::Native { address: reached, .. } if reached == address));
    listening.abort();
}

#[test]
fn a_pairing_whose_last_answer_was_lost_took_only_when_the_key_is_let_in() {
    let refused = took(&Err(adroit_link::Error::Refused("no".into()))).unwrap_err();
    assert!(refused.contains("did not finish pairing"), "{refused}");
    let unknown = took(&Err(adroit_link::Error::Timeout)).unwrap_err();
    assert!(unknown.contains("may have paired"), "{unknown}");
}

#[test]
fn a_machine_moved_is_reached_where_it_moved_by_every_clone() {
    let dir = tempfile::tempdir().unwrap();
    let target = Target::Native {
        address: "192.0.2.1:7413".into(),
        server: "ab".repeat(32),
    };
    let remote = Remote::with_key(&target, "default", &dir.path().join("client.key")).unwrap();
    let kept = remote.clone();
    remote.moved_to("box.example.com:7413");
    assert_eq!(kept.name(), "box.example.com:7413");
    assert!(!kept.is_local());
}

#[test]
fn this_computer_s_server_is_the_work_instance_s_and_is_named_so() {
    let dir = tempfile::tempdir().unwrap();
    let remote = Remote::with_key(&Target::Local, "w", &dir.path().join("client.key")).unwrap();
    assert!(remote.is_local());
    assert_eq!(remote.name(), "this computer");
    assert_eq!(
        local_server_dir("w"),
        adroit_model::paths::remote_dir(&adroit_model::paths::instance_dir(
            &adroit_model::paths::state_dir(),
            "w"
        ))
    );
}

fn hello() -> Hello {
    let instance = "a".repeat(32);
    let endpoint = |generation: &str, protocols: Vec<u32>| adroit_protocol::RemoteEndpoint {
        instance: instance.clone(),
        generation: generation.into(),
        pid: 1,
        socket: format!("/tmp/adroit-r-501/{instance}/{generation}.sock").into(),
        build: "test".into(),
        protocols,
    };
    Hello {
        speaks: SPOKEN.to_vec(),
        build: "test".into(),
        endpoint: Some(endpoint(&"b".repeat(32), vec![SPOKEN[0].0])),
        terminal: Some(endpoint(&"c".repeat(32), adroit_term::SPEAKS.to_vec())),
        mutation_epoch: Some(1),
    }
}

fn moved(endpoint: &mut adroit_protocol::RemoteEndpoint, generation: String) {
    endpoint.socket = format!("/tmp/adroit-r-501/{}/{generation}.sock", endpoint.instance).into();
    endpoint.generation = generation;
}

#[test]
fn hosts_the_window_speaks_with_are_admitted_on_a_first_connection() {
    let hello = hello();
    let info = admit(&hello, None).unwrap();
    assert_eq!(Some(&info.work), hello.endpoint.as_ref());
    assert_eq!(Some(&info.terminal), hello.terminal.as_ref());
    assert_eq!(info.instance, "a".repeat(32));
}

#[test]
fn a_server_that_names_no_hosts_is_refused() {
    let mut silent = hello();
    silent.endpoint = None;
    let refused = admit(&silent, None).unwrap_err();
    assert!(refused.contains("did not say which hosts"), "{refused}");
}

#[test]
fn hosts_that_speak_none_of_the_window_s_protocols_are_refused() {
    let mut work = hello();
    work.endpoint.as_mut().unwrap().protocols = vec![u32::MAX];
    let refused = admit(&work, None).unwrap_err();
    assert!(refused.contains("protocols are incompatible"), "{refused}");
    let mut terminal = hello();
    terminal.terminal.as_mut().unwrap().protocols = vec![u32::MAX];
    let refused = admit(&terminal, None).unwrap_err();
    assert!(refused.contains("protocols are incompatible"), "{refused}");
}

#[test]
fn a_reconnection_is_refused_once_the_terminal_host_was_replaced() {
    let seen = admit(&hello(), None).unwrap();
    let mut replaced = hello();
    moved(replaced.terminal.as_mut().unwrap(), "d".repeat(32));
    let refused = admit(&replaced, Some(&seen)).unwrap_err();
    assert!(refused.contains("generation changed"), "{refused}");
}

#[test]
fn a_reconnection_to_a_replaced_work_host_beside_the_same_terminal_host_is_admitted() {
    let seen = admit(&hello(), None).unwrap();
    let mut replaced = hello();
    moved(replaced.endpoint.as_mut().unwrap(), "e".repeat(32));
    let info = admit(&replaced, Some(&seen)).unwrap();
    assert_eq!(Some(&info.work), replaced.endpoint.as_ref());
}

#[test]
fn the_client_key_is_kept_in_adroit_s_own_state_folder() {
    assert!(client_key().starts_with(adroit_model::paths::state_dir().join("adroit")));
}

#[cfg(unix)]
#[tokio::test]
async fn this_computer_s_server_is_linked_with_no_pairing_and_its_hosts_checked() {
    use tokio::io::AsyncWriteExt;
    let mut server = crate::testing::FakeServer::start(None);
    let key = tempfile::tempdir().unwrap();
    let remote = Remote::local_in(server.dir(), &key.path().join("client.key")).unwrap();
    let silent = {
        let remote = remote.clone();
        tokio::spawn(async move { remote.connect(None).await.map(|_| ()) })
    };
    let mut control = server.control().await;
    let mut said = hello();
    said.mutation_epoch = None;
    control
        .write_all(adroit_protocol::encode(&said).as_bytes())
        .await
        .unwrap();
    let refused = silent.await.unwrap().unwrap_err();
    assert!(refused.contains("takes no changes"), "{refused}");
}

#[cfg(unix)]
#[tokio::test]
async fn no_server_on_this_computer_is_told_as_such() {
    let dir = tempfile::tempdir().unwrap();
    let remote = Remote::local_in(dir.path(), &dir.path().join("client.key")).unwrap();
    let Err(refused) = remote.connect(None).await else {
        panic!("linked to no server");
    };
    assert!(refused.contains("no Adroit Server runs"), "{refused}");
}

#[cfg(unix)]
#[tokio::test]
async fn a_server_that_does_not_answer_is_started_and_linked_to_once_it_answers() {
    use tokio::io::AsyncWriteExt;
    let dir = tempfile::Builder::new()
        .prefix("adroit-s-")
        .tempdir_in(adroit_sys::local::temp_dir())
        .unwrap();
    adroit_sys::fs::set_mode(dir.path(), 0o700).unwrap();
    let (started, mut running) = tokio::sync::mpsc::unbounded_channel();
    let starter = {
        let (dir, handle) = (dir.path().to_path_buf(), tokio::runtime::Handle::current());
        Starter::new(move || {
            let _entered = handle.enter();
            started
                .send(crate::testing::FakeServer::start_in(&dir, None))
                .unwrap();
            Ok(())
        })
    };
    let key = tempfile::tempdir().unwrap();
    let remote = Remote::local_started(dir.path(), &key.path().join("client.key"), starter);
    let connecting = {
        let remote = remote.unwrap();
        tokio::spawn(async move { remote.connect(None).await.map(|_| ()) })
    };
    let mut server = running.recv().await.unwrap();
    let mut said = hello();
    said.mutation_epoch = None;
    server
        .control()
        .await
        .write_all(adroit_protocol::encode(&said).as_bytes())
        .await
        .unwrap();
    // Linked: the started server's work host answered, if not to the liking.
    let refused = connecting.await.unwrap().unwrap_err();
    assert!(refused.contains("takes no changes"), "{refused}");
    assert!(running.try_recv().is_err(), "started more than once");
}

#[cfg(unix)]
#[tokio::test]
async fn a_server_that_cannot_be_started_is_told_as_such() {
    let dir = tempfile::tempdir().unwrap();
    let starter = Starter::new(|| Err(std::io::Error::other("no adroit-server")));
    let remote =
        Remote::local_started(dir.path(), &dir.path().join("client.key"), starter).unwrap();
    let Err(refused) = remote.connect(None).await else {
        panic!("linked to no server");
    };
    assert!(refused.contains("no Adroit Server runs"), "{refused}");
    assert!(refused.contains("no adroit-server"), "{refused}");
}

#[cfg(unix)]
#[tokio::test(start_paused = true)]
async fn a_server_started_that_never_answers_is_given_up_on() {
    let dir = tempfile::tempdir().unwrap();
    let remote = Remote::local_started(
        dir.path(),
        &dir.path().join("client.key"),
        Starter::new(|| Ok(())),
    )
    .unwrap();
    let Err(refused) = remote.connect(None).await else {
        panic!("linked to no server");
    };
    assert!(refused.contains("did not answer"), "{refused}");
}

#[cfg(unix)]
#[tokio::test]
async fn a_server_s_hosts_are_reached_through_streams_of_one_link() {
    use tokio::io::AsyncWriteExt;
    let terminals = tempfile::Builder::new()
        .prefix("adroit-t-")
        .tempdir_in(adroit_sys::local::temp_dir())
        .unwrap();
    adroit_sys::fs::set_mode(terminals.path(), 0o700).unwrap();
    let terminal = terminals.path().join("daemon.sock");
    let serving = crate::native_test_daemon::serve_process(terminal.clone());
    while !terminal.exists() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let mut server = crate::testing::FakeServer::start(Some(terminal));
    let key = tempfile::tempdir().unwrap();
    let remote = Remote::local_in(server.dir(), &key.path().join("client.key")).unwrap();
    let connecting = {
        let remote = remote.clone();
        tokio::spawn(async move { remote.connect(None).await })
    };
    let said = hello();
    server
        .control()
        .await
        .write_all(adroit_protocol::encode(&said).as_bytes())
        .await
        .unwrap();
    let tunnel = connecting.await.unwrap().unwrap();
    assert_eq!(Some(&tunnel.info().work), said.endpoint.as_ref());
    assert_eq!(tunnel.reached(), "this computer");
    assert!(remote.terminal().sessions().await.unwrap().is_empty());
    let _second = tunnel.control().unwrap();
    server.control().await;
    serving.abort();
}
