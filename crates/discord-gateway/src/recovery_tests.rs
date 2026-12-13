//! Offline socket regressions for bounded recovery of an established session.
use super::{tests::*, *};
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::{
	WebSocketStream, accept_async,
	tungstenite::protocol::{CloseFrame, frame::coding::CloseCode},
};

struct Gateway {
	initial: TcpListener,
	resume: TcpListener,
	reconnect: Notify,
	finished: Notify,
	manual: AtomicBool,
	reports: std::sync::Mutex<Vec<Report>>,
}

impl Gateway {
	async fn new() -> Self {
		Self {
			initial: TcpListener::bind("127.0.0.1:0").await.unwrap(),
			resume: TcpListener::bind("127.0.0.1:0").await.unwrap(),
			reconnect: Notify::new(),
			finished: Notify::new(),
			manual: AtomicBool::new(false),
			reports: Default::default(),
		}
	}

	async fn run(&self, server: impl std::future::Future<Output = ()>) {
		self.run_until(server, Failure::Expired).await;
	}

	async fn run_until(&self, server: impl std::future::Future<Output = ()>, end: Failure) {
		timeout(Duration::from_secs(10), async {
			let initial = format!("ws://{}/", self.initial.local_addr().unwrap());
			let resume = format!("ws://{}/", self.resume.local_addr().unwrap());
			let client = async {
				let result = run_recoverable(
					Arc::new(
						SessionSecret::from_owner_input("synthetic-recovery-secret".into())
							.unwrap(),
					),
					"wss://gateway.discord.gg/".into(),
					watch::channel(None).1,
					mpsc::channel(1).1,
					None,
					Some(&self.reconnect),
					&|report| self.reports.lock().unwrap().push(report),
					|event| {
						if matches!(event, Event::Disconnected)
							&& !self.manual.load(Ordering::Relaxed)
						{
							self.reconnect.notify_one();
						}
						Ok(())
					},
					Some((&initial, &resume)),
				)
				.await;
				self.finished.notify_one();
				result
			};
			let ((), result) = tokio::join!(server, client);
			assert_eq!(result, Err(end));
		})
		.await
		.expect("synthetic gateway recovery exceeded its bounded deadline");
	}

	async fn socket(&self, resume: bool, op: Option<u64>) -> WebSocketStream<TcpStream> {
		let (stream, resumed) = tokio::select! {
			result = self.initial.accept() => (result.unwrap().0, false),
			result = self.resume.accept() => (result.unwrap().0, true),
		};
		assert_eq!(resumed, resume, "recovery selected the wrong gateway URL");
		Self::open(stream, op).await
	}

	async fn open(stream: TcpStream, op: Option<u64>) -> WebSocketStream<TcpStream> {
		let mut socket = accept_async(stream).await.unwrap();
		if let Some(op) = op {
			send(
				&mut socket,
				json!({"op":10,"d":{"heartbeat_interval":30000}}),
			)
			.await;
			let handshake = packet(&mut socket).await;
			assert_eq!(handshake["op"], op);
			if op == 6 {
				assert_eq!(handshake["d"]["session_id"], "synthetic-recovery-session");
			} else {
				send(&mut socket, json!({"op":1,"d":null})).await;
				let heartbeat = packet(&mut socket).await;
				assert_eq!(heartbeat["op"], 40);
				assert!(
					heartbeat["d"]["seq"].is_null(),
					"Identify must clear the resume sequence"
				);
				send(&mut socket, json!({"op":11,"d":null})).await;
			}
		}
		socket
	}

	async fn establish(&self) {
		self.identified().await;
	}

	/// A fresh session at the original address, taken through READY.
	async fn identified(&self) -> WebSocketStream<TcpStream> {
		let mut socket = self.socket(false, Some(2)).await;
		let mut ready = ready(41, "synthetic-recovery-session");
		ready["d"]["resume_gateway_url"] = json!("wss://gateway-resume.discord.gg/");
		send(&mut socket, ready).await;
		acknowledge(&mut socket, 41).await;
		socket
	}

	async fn stop(&self, mut socket: WebSocketStream<TcpStream>) {
		close(&mut socket, 4004).await;
		tokio::select! {
			() = self.finished.notified() => {},
			_ = self.initial.accept() => panic!("terminal close must not reconnect"),
			_ = self.resume.accept() => panic!("terminal close must not resume"),
		}
	}
}

async fn close(socket: &mut WebSocketStream<TcpStream>, code: u16) {
	socket
		.send(Frame::Close(Some(CloseFrame {
			code: CloseCode::from(code),
			reason: "synthetic close".into(),
		})))
		.await
		.unwrap();
}

#[tokio::test]
async fn three_failed_resumes_identify_at_original_gateway() {
	let gateway = Gateway::new().await;
	gateway
		.run(async {
			gateway.establish().await;
			drop(gateway.socket(true, None).await);
			for _ in 0..2 {
				drop(gateway.socket(true, Some(6)).await);
			}
			gateway.stop(gateway.socket(false, Some(2)).await).await;
		})
		.await;
}

#[tokio::test]
async fn resumed_session_resets_consecutive_failure_budget() {
	let gateway = Gateway::new().await;
	gateway
		.run(async {
			gateway.establish().await;
			for _ in 0..2 {
				drop(gateway.socket(true, Some(6)).await);
			}
			let mut socket = gateway.socket(true, Some(6)).await;
			send(&mut socket, json!({"op":0,"t":"RESUMED","s":42,"d":{}})).await;
			acknowledge(&mut socket, 42).await;
			drop(socket);
			for _ in 0..3 {
				drop(gateway.socket(true, Some(6)).await);
			}
			gateway.stop(gateway.socket(false, Some(2)).await).await;
		})
		.await;
}

#[tokio::test]
async fn manual_recovery_does_not_exhaust_resume_budget() {
	let gateway = Gateway::new().await;
	gateway
		.run(async {
			gateway.establish().await;
			let mut socket = gateway.socket(true, None).await;
			gateway.manual.store(true, Ordering::Relaxed);
			for op in [Some(6), None, Some(6), Some(6)] {
				gateway.reconnect.notify_one();
				let next = gateway.socket(true, op).await;
				drop(socket);
				socket = next;
			}
			gateway.stop(socket).await;
		})
		.await;
}

#[tokio::test]
async fn expired_session_before_hello_stops_recovery() {
	let gateway = Gateway::new().await;
	gateway
		.run(async {
			gateway.establish().await;
			gateway.stop(gateway.socket(true, None).await).await;
		})
		.await;
}

#[tokio::test]
async fn invalid_session_before_hello_identifies_at_original_gateway() {
	let gateway = Gateway::new().await;
	gateway
		.run(async {
			gateway.establish().await;
			let mut socket = gateway.socket(true, None).await;
			close(&mut socket, 4009).await;
			let next = gateway.socket(false, Some(2)).await;
			drop(socket);
			gateway.stop(next).await;
		})
		.await;
}

/// Moves the client to `sequence` and reads heartbeats until one carries it. This skips
/// heartbeats queued earlier, such as READY's own, and the client reads any earlier ack
/// before the next probe can go out.
/// AUTH_SESSION_CHANGE only advances the dispatch cursor; it does not reset recovery state.
async fn drain(socket: &mut WebSocketStream<TcpStream>, sequence: u64) {
	send(
		socket,
		json!({"op":0,"t":"AUTH_SESSION_CHANGE","s":sequence,"d":{}}),
	)
	.await;
	send(socket, json!({"op":1,"d":null})).await;
	loop {
		let heartbeat = packet(socket).await;
		assert_eq!(heartbeat["op"], 40);
		if heartbeat["d"]["seq"] == sequence {
			return;
		}
		assert!(heartbeat["d"]["seq"].as_u64() < Some(sequence));
	}
}

/// Regression: the probe used to be read from a queue that could still hold READY's
/// heartbeat. The ack then sometimes reached the client before the probe left, and the
/// unanswered probe dropped the socket on slow CI runners.
#[tokio::test]
async fn recovery_probes_a_ready_socket_and_resumes_only_when_it_is_silent() {
	let gateway = Gateway::new().await;
	gateway
		.run(async {
			let mut socket = gateway.socket(false, Some(2)).await;
			let mut ready = ready(41, "synthetic-recovery-session");
			ready["d"]["resume_gateway_url"] = json!("wss://gateway-resume.discord.gg/");
			send(&mut socket, ready).await;
			acknowledge(&mut socket, 41).await;
			gateway.manual.store(true, Ordering::Relaxed);
			// A healthy socket acknowledges the probe heartbeat and is kept.
			drain(&mut socket, 42).await;
			gateway.reconnect.notify_one();
			// The client and this server share one task. Yielding here lets the client send
			// its probe before this server sends the ack below. A timer heartbeat may also
			// be queued, and the read below may take it for the probe. That is fine, because
			// the ack still reaches the client after the probe went out.
			tokio::task::yield_now().await;
			let probe = packet(&mut socket).await;
			assert_eq!(
				(probe["op"].clone(), probe["d"]["seq"].clone()),
				(json!(40), json!(42))
			);
			send(&mut socket, json!({"op":11,"d":null})).await;
			// The socket is still read after the ack. If the ack had not cleared the probe,
			// the next signal would send no probe and the read below would fail.
			drain(&mut socket, 43).await;
			// A silently dead socket is replaced by a resume once the probe goes unanswered.
			gateway.reconnect.notify_one();
			let probe = packet(&mut socket).await;
			assert_eq!(
				(probe["op"].clone(), probe["d"]["seq"].clone()),
				(json!(40), json!(43))
			);
			let next = gateway.socket(true, Some(6)).await;
			drop(socket);
			gateway.stop(next).await;
		})
		.await;
}

/// Regression (#1043): traffic this client cannot read after READY used to end the session
/// and leave the app signed out. It now starts a fresh session, never a resume past the
/// unread event, and still stops once the budget is spent.
#[tokio::test]
async fn unreadable_dispatch_after_ready_identifies_again_until_the_budget_is_spent() {
	let gateway = Gateway::new().await;
	gateway.manual.store(true, Ordering::Relaxed);
	let unreadable = || json!({"op":0,"t":"MESSAGE_CREATE","s":42,"d":{}});
	gateway
		.run_until(
			async {
				let mut socket = gateway.identified().await;
				for _ in 0..RECOVERY_WAITS.len() {
					send(&mut socket, unreadable()).await;
					socket = gateway.identified().await;
				}
				send(&mut socket, unreadable()).await;
				tokio::select! {
					() = gateway.finished.notified() => {},
					_ = gateway.initial.accept() => panic!("a spent budget must not identify"),
					_ = gateway.resume.accept() => panic!("a spent budget must not resume"),
				}
			},
			Failure::Protocol,
		)
		.await;
	let reports = gateway.reports.lock().unwrap();
	let actions: Vec<_> = reports.iter().map(|report| report.action).collect();
	assert!(matches!(
		actions[..],
		[
			Action::Recovering { .. },
			Action::Recovering { .. },
			Action::Recovering { .. },
			Action::BudgetSpent
		]
	));
	assert!(
		reports
			.iter()
			.all(|report| report.ready && report.dispatch == "MESSAGE_CREATE")
	);
}

/// A stop-listed close stays a deliberate stop after READY: no fresh session is spent on it.
#[tokio::test]
async fn stop_listed_close_after_ready_is_not_recovered() {
	let gateway = Gateway::new().await;
	gateway.manual.store(true, Ordering::Relaxed);
	gateway
		.run_until(
			async {
				let mut socket = gateway.identified().await;
				close(&mut socket, 4008).await;
				tokio::select! {
					() = gateway.finished.notified() => {},
					_ = gateway.initial.accept() => panic!("a stop-listed close must not identify"),
					_ = gateway.resume.accept() => panic!("a stop-listed close must not resume"),
				}
			},
			Failure::ProtocolAt(
				"Gateway rejected the session or its traffic; reconnect explicitly",
			),
		)
		.await;
	assert_eq!(
		gateway
			.reports
			.lock()
			.unwrap()
			.last()
			.map(|report| (report.code, report.action)),
		Some((Some(4008), Action::Stopped))
	);
}

#[test]
fn recovery_budget_refills_only_after_its_window() {
	let mut budget = RecoveryBudget::default();
	let start = Instant::now();
	for _ in 0..RECOVERY_WAITS.len() {
		assert!(budget.charge(start).is_some());
	}
	assert!(
		budget
			.charge(start + RECOVERY_WINDOW - Duration::from_secs(1))
			.is_none()
	);
	assert_eq!(
		budget
			.charge(start + RECOVERY_WINDOW)
			.map(|(count, _)| count),
		Some(1)
	);
}
