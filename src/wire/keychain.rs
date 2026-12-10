use security_framework::{
    access_control::{ProtectionMode, SecAccessControl},
    passwords::{PasswordOptions, generic_password, set_generic_password_options},
};

const SERVICE: &str = "org.minifish.herdrlet.ssh";
const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;

fn options(account: &str) -> PasswordOptions {
    let mut options = PasswordOptions::new_generic_password(SERVICE, account);
    options.set_access_synchronized(Some(false));
    options
}

pub(super) fn get(account: &str) -> Result<Option<Vec<u8>>, String> {
    match generic_password(options(account)) {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.code() == ERR_SEC_ITEM_NOT_FOUND => Ok(None),
        Err(error) => Err(format!(
            "Could not read SSH credentials from Keychain: {error}"
        )),
    }
}

pub(super) fn set(account: &str, value: &[u8]) -> Result<(), String> {
    let mut options = options(account);
    let access = SecAccessControl::create_with_protection(
        Some(ProtectionMode::AccessibleWhenUnlockedThisDeviceOnly),
        0,
    )
    .map_err(|error| format!("Could not protect SSH credentials in Keychain: {error}"))?;
    options.set_access_control(access);
    set_generic_password_options(value, options)
        .map_err(|error| format!("Could not store SSH credentials in Keychain: {error}"))
}
