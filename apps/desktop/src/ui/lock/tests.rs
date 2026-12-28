use super::{Gate, Operation, Outcome, UserConsentVerificationResult};

#[test]
fn app_password_survives_restart_relocks_on_blur_and_only_changes_after_verification() -> Outcome<()>
{
    let password = "synthetic 猫 phrase";
    let replacement = "another synthetic phrase";
    let mut gate = Gate::restore(Ok(None));
    gate.background();
    assert!(!gate.locked());
    assert!(gate.password(Operation::Set, "", "", "").is_err());
    assert!(
        gate.password(Operation::Set, "", "1234567", "1234567")
            .is_err()
    );
    assert!(
        gate.password(Operation::Set, "", "12345678", "12345678")
            .is_ok()
    );
    assert!(
        gate.password(Operation::Set, "", password, "different")
            .is_err()
    );
    let enabled = gate.password(Operation::Set, "", password, password)?;
    let mut saved = None;
    gate.apply(enabled, |bytes| {
        saved = bytes.map(<[u8]>::to_vec);
        Ok(())
    })?;
    let record = saved.as_deref().ok_or("Missing saved lock")?;
    assert!(
        !record
            .windows(password.len())
            .any(|v| v == password.as_bytes())
    );
    assert!(!gate.locked());
    let mut gate = Gate::restore(Ok(saved));
    assert!(gate.locked());
    assert!(gate.hello(UserConsentVerificationResult::Verified).is_err());
    assert!(gate.password(Operation::Remove, password, "", "").is_err());
    assert!(
        gate.password(Operation::Unlock, replacement, "", "")
            .is_err()
    );
    let opened = gate.password(Operation::Unlock, password, "", "")?;
    gate.apply(opened, |_| panic!("Unlock must not change the vault"))?;
    assert!(!gate.locked());
    for change in [Operation::Set, Operation::EnableHello, Operation::Remove] {
        assert!(
            gate.password(change, "wrong", replacement, replacement)
                .is_err()
        );
    }
    let changed = gate.password(Operation::Set, password, replacement, replacement)?;
    assert!(gate.apply(changed.clone(), |_| Err("Read only")).is_err());
    gate.background();
    assert!(gate.locked());
    gate = gate.password(Operation::Unlock, password, "", "")?;
    gate.apply(changed, |_| Ok(()))?;
    gate.background();
    assert!(gate.password(Operation::Unlock, password, "", "").is_err());
    gate = gate.password(Operation::Unlock, replacement, "", "")?;
    gate = gate.password(Operation::EnableHello, replacement, "", "")?;
    gate.background();
    for failure in [
        UserConsentVerificationResult::Canceled,
        UserConsentVerificationResult::DeviceNotPresent,
        UserConsentVerificationResult::RetriesExhausted,
    ] {
        assert!(gate.hello(failure).is_err());
        assert!(gate.locked());
    }
    gate = gate.hello(UserConsentVerificationResult::Verified)?;
    assert!(!gate.locked());
    gate = gate.password(Operation::DisableHello, replacement, "", "")?;
    gate.background();
    assert!(gate.hello(UserConsentVerificationResult::Verified).is_err());
    gate = gate.password(Operation::Unlock, replacement, "", "")?;
    let disabled = gate.password(Operation::Remove, replacement, "", "")?;
    gate.apply(disabled, |bytes| {
        assert!(bytes.is_none());
        Ok(())
    })?;
    gate.background();
    assert!(!gate.locked());
    Ok(())
}

#[test]
fn unreadable_lock_never_becomes_an_unprotected_profile() {
    for state in [
        Err("Unavailable"),
        Ok(Some(b"{}".to_vec())),
        Ok(Some(br#"{"verifier":"invalid","hello":true}"#.to_vec())),
    ] {
        let mut gate = Gate::restore(state);
        gate.background();
        assert!(gate.locked());
        assert!(gate.password(Operation::Unlock, "", "", "").is_err());
        assert!(
            gate.password(Operation::Set, "", "new passphrase", "new passphrase")
                .is_err()
        );
        assert!(gate.hello(UserConsentVerificationResult::Verified).is_err());
    }
}
