use super::*;

fn pause_open(
    service: &Arc<BrowseService>,
    session: &BrowseSessionInfo,
    path_ref: &BrowsePathRef,
) -> (
    Arc<TestPublishGate>,
    thread::JoinHandle<Result<BrowsePage, BrowseError>>,
) {
    let gate = Arc::new(TestPublishGate::default());
    *service.test_open_gate.lock().unwrap() = Some(Arc::clone(&gate));
    let worker_service = Arc::clone(service);
    let session_id = session.session_id.clone();
    let path_ref = path_ref.clone();
    let worker =
        thread::spawn(move || worker_service.start_enumeration(&session_id, "open", &path_ref, 1));
    gate.wait_until_reached();
    // Fail promptly if a regression moves directory I/O back under the table lock.
    if service.sessions.try_lock().is_err() {
        gate.release();
        panic!("blocked directory open holds the session table");
    }
    (gate, worker)
}

#[test]
fn blocked_open_allows_other_sessions_to_page_and_cancel_before_io_returns() {
    let fixture = Fixture::new();
    create_fixture_files(&fixture, 3);
    let service = Arc::new(service(BrowseLimits::default()));
    let left = service.start_session(fixture.directory()).unwrap();
    let right = service.start_session(fixture.directory()).unwrap();
    let (gate, worker) = pause_open(&service, &left, &left.root_path_ref);

    let first = service
        .start_enumeration(&right.session_id, "right", &right.root_path_ref, 1)
        .unwrap();
    let second = service
        .next_page(&right.session_id, first.next_cursor.as_deref().unwrap(), 1)
        .unwrap();
    assert_eq!(second.entries.len(), 1);
    assert_eq!(
        service.cancel_request(&left.session_id, "wrong"),
        Err(BrowseError::StaleEnumeration)
    );
    service.cancel_request(&left.session_id, "open").unwrap();
    // A cancellation for a blocked open must not cancel the next request.
    let fresh = service
        .start_enumeration(&left.session_id, "again", &left.root_path_ref, 1)
        .unwrap();
    gate.release();
    assert_eq!(worker.join().unwrap(), Err(BrowseError::Cancelled));
    service.validate_page(&fresh).unwrap();
    service.validate_page(&second).unwrap();
}

#[test]
fn late_open_cannot_replace_a_newer_open_even_with_a_reused_request_id() {
    let fixture = Fixture::new();
    create_fixture_files(&fixture, 3);
    let service = Arc::new(service(BrowseLimits::default()));
    let s = service.start_session(fixture.directory()).unwrap();
    let (gate, worker) = pause_open(&service, &s, &s.root_path_ref);
    let fresh = service
        .start_enumeration(&s.session_id, "open", &s.root_path_ref, 1)
        .unwrap();
    gate.release();
    assert_eq!(worker.join().unwrap(), Err(BrowseError::StalePublication));
    service.validate_page(&fresh).unwrap();
    assert_eq!(service.state_counts(&s.session_id).unwrap(), (1, 1));
}

#[test]
fn invalidation_and_disposal_revoke_pending_opens() {
    let fixture = Fixture::new();
    let service = Arc::new(service(BrowseLimits::default()));
    let s = service.start_session(fixture.directory()).unwrap();
    let (gate, worker) = pause_open(&service, &s, &s.root_path_ref);
    service.invalidate(&s.session_id).unwrap();
    gate.release();
    assert_eq!(worker.join().unwrap(), Err(BrowseError::StalePublication));
    let (gate, worker) = pause_open(&service, &s, &s.root_path_ref);
    service.dispose_session(&s.session_id).unwrap();
    gate.release();
    assert_eq!(worker.join().unwrap(), Err(BrowseError::Cancelled));
    assert_eq!(service.resource_counts(), BrowseResourceCounts::default());
}

#[test]
fn replaced_child_during_open_keeps_the_previous_page_without_leaking_a_pin() {
    let fixture = Fixture::new();
    let child = fixture.root.join("child");
    fs::create_dir(&child).unwrap();
    let service = Arc::new(service(BrowseLimits::default()));
    let s = service.start_session(fixture.directory()).unwrap();
    let previous = service
        .start_enumeration(&s.session_id, "root", &s.root_path_ref, 10)
        .unwrap();
    let target = previous.entries[0].path_ref.as_ref().unwrap();
    let (gate, worker) = pause_open(&service, &s, target);
    fs::rename(&child, fixture.root.join("old")).unwrap();
    fs::create_dir(&child).unwrap();
    gate.release();
    assert_eq!(
        worker.join().unwrap(),
        Err(BrowseError::DirectoryUnavailable)
    );
    service.validate_page(&previous).unwrap();
    assert_eq!(
        service.cancel_request(&s.session_id, "open"),
        Err(BrowseError::StaleEnumeration)
    );
    service.release_page(&previous).unwrap();
    assert_eq!(service.state_counts(&s.session_id).unwrap(), (1, 0));
}
