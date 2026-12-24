use super::*;
use oktz_plugin_api::{ProcessAction, ProcessControl};

#[derive(Debug, Default)]
pub struct PermintaanProses {
    aksi: Mutex<Option<ProcessAction>>,
    notify: tokio::sync::Notify,
}

impl ProcessControl for PermintaanProses {
    fn request(&self, action: ProcessAction) -> Result<(), String> {
        *self.aksi.lock().unwrap_or_else(|e| e.into_inner()) = Some(action);
        Ok(())
    }
}

impl PermintaanProses {
    pub fn aktifkan(&self) {
        self.notify.notify_waiters();
    }

    pub async fn tunggu(&self) -> ProcessAction {
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if let Some(action) = *self.aksi.lock().unwrap_or_else(|e| e.into_inner()) {
                return action;
            }
            notified.await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn request_is_delivered_after_activation() {
        let proses = PermintaanProses::default();
        assert_eq!(proses.request(ProcessAction::Restart), Ok(()));
        proses.aktifkan();
        assert_eq!(proses.tunggu().await, ProcessAction::Restart);
    }
}
