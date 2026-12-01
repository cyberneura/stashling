//! "Launch at Login" through `SMAppService.mainAppService` (macOS 13+).
//!
//! The OS owns the state: the user can also turn it off in System Settings >
//! General > Login Items, so it is read back instead of being stored by the app.

use objc2_service_management::{SMAppService, SMAppServiceStatus};

pub fn is_enabled() -> bool {
    status() == SMAppServiceStatus::Enabled
}

pub fn requires_approval() -> bool {
    status() == SMAppServiceStatus::RequiresApproval
}

fn status() -> SMAppServiceStatus {
    unsafe { SMAppService::mainAppService().status() }
}

pub fn set_enabled(on: bool) -> Result<(), String> {
    let service = unsafe { SMAppService::mainAppService() };
    let result = if on {
        unsafe { service.registerAndReturnError() }
    } else {
        unsafe { service.unregisterAndReturnError() }
    };
    result.map_err(|e| e.localizedDescription().to_string())
}

pub fn open_login_items_settings() {
    unsafe { SMAppService::openSystemSettingsLoginItems() }
}
