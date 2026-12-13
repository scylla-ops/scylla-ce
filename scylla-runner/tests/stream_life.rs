//! The test of the life of a stream, against the real server of the Community edition behind a
//! proxy that cuts each connection at a fixed age: a runner that closes its streams before this
//! age keeps its job and each line of it.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use scylla_domain::identity::actors::ActorId;
use scylla_domain::projects::pipelines::PipelineHolder;
use scylla_proto::pipelines::v1::{node, Exec, JobStatus};
use scylla_runner_sdk::{Runner, Settings};
use scylla_testkit::{exec_node, text, TestApp};
use sqlx::PgPool;
use tokio::io::copy_bidirectional;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;
use tokio::time::{sleep, timeout};

/// The age at which the proxy cuts a connection.
const CUT: Duration = Duration::from_secs(4);

/// The number of lines of the job, one each tenth of a second: the job is longer than `CUT`.
const LINES: usize = 60;

/// A proxy in front of the server.
struct Proxy {
    /// The address of the proxy.
    addr: SocketAddr,
    /// The number of connections that the proxy took.
    connections: Arc<AtomicUsize>,
    /// The number of connections that the proxy cut at the age `CUT`.
    cuts: Arc<AtomicUsize>,
}

/// Starts a proxy that sends each connection to the server, and cuts it at the age `CUT`.
async fn proxy(server: SocketAddr) -> Proxy {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let connections = Arc::new(AtomicUsize::new(0));
    let cuts = Arc::new(AtomicUsize::new(0));
    let (taken, cut) = (Arc::clone(&connections), Arc::clone(&cuts));
    tokio::spawn(async move {
        while let Ok((mut client, _)) = listener.accept().await {
            let (taken, cut) = (Arc::clone(&taken), Arc::clone(&cut));
            tokio::spawn(async move {
                let Ok(mut server) = TcpStream::connect(server).await else {
                    return;
                };
                taken.fetch_add(1, Ordering::Relaxed);
                let copy = copy_bidirectional(&mut client, &mut server);
                if timeout(CUT, copy).await.is_err() {
                    cut.fetch_add(1, Ordering::Relaxed);
                }
            });
        }
    });
    Proxy {
        addr,
        connections,
        cuts,
    }
}

/// The runner closes each stream before the proxy cuts it, and opens a new one at once: the job
/// that runs across the streams completes with each of its lines, and the proxy cuts nothing.
#[sqlx::test(migrations = false)]
async fn the_runner_closes_its_streams_before_a_proxy_cuts_them(pool: PgPool) {
    // given
    let app = TestApp::spawn(pool, scylla_ce::edition()).await;
    let owner = app.user().await;
    let workspace = app.workspace_of(owner).await;
    let project = text(&app.create_project(owner, "alpha").await.unwrap().id).to_owned();
    let mut build = exec_node("build", &[]);
    let command =
        format!("i=1; while [ $i -le {LINES} ]; do echo line $i; i=$((i+1)); sleep 0.1; done");
    build.step = Some(node::Step::Exec(Exec {
        argv: vec!["sh".to_owned(), "-c".to_owned(), command],
    }));
    let pipeline = app
        .create_pipeline(owner, &project, vec![build])
        .await
        .unwrap();
    let proxy = proxy(app.addr).await;
    let created = app.create_app(owner, workspace, true).await.unwrap();
    let url = format!("http://{}", proxy.addr);
    let config = scylla_runner_sdk::join(&url, &created.join_code)
        .await
        .unwrap();
    let runner = ActorId::parse(&config.app_id).unwrap();
    app.grant(&[PipelineHolder::RUNNER.of(workspace, runner)])
        .await;
    let root = std::env::temp_dir().join(format!("scylla-runner-{}", ActorId::generate()));
    let mut settings = Settings::new(root.clone());
    settings.stream_life = Some(Duration::from_secs(1));
    let runner = Runner::builder().build().unwrap();
    let (stop, stopped) = oneshot::channel::<()>();
    let task = tokio::spawn(async move {
        runner
            .run(config, settings, async {
                let _ = stopped.await;
            })
            .await
    });

    // when
    let job = app.run_pipeline(owner, text(&pipeline.id)).await.unwrap();
    let id = text(&job.id).to_owned();
    let mut ended = job;
    for _ in 0..600 {
        ended = app.get_job(owner, &id).await.unwrap();
        if ended.status != JobStatus::Pending as i32 && ended.status != JobStatus::Running as i32 {
            break;
        }
        sleep(Duration::from_millis(100)).await;
    }
    let logs = app.tail_job_logs(owner, &id, "build", "").await.unwrap();
    let _ = stop.send(());
    let _ = task.await;
    let _ = std::fs::remove_dir_all(&root);

    // then
    assert_eq!(ended.status, JobStatus::Completed as i32, "{}", ended.error);
    let lines: Vec<_> = logs
        .iter()
        .flat_map(|batch| &batch.lines)
        .map(|line| line.text.clone())
        .collect();
    let expected: Vec<_> = (1..=LINES).map(|line| format!("line {line}")).collect();
    assert_eq!(lines, expected);
    let connections = proxy.connections.load(Ordering::Relaxed);
    assert!(connections >= 4, "{connections} connections");
    assert_eq!(proxy.cuts.load(Ordering::Relaxed), 0);
}
