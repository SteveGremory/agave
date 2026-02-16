/// Module responsible for notifying plugins of transactions
use {
    crate::geyser_plugin_manager::LockFreeGeyserPluginManager,
    agave_geyser_plugin_interface::geyser_plugin_interface::{
        ReplicaTransactionInfoV3, ReplicaTransactionInfoVersions,
    },
    log::*,
    solana_clock::Slot,
    solana_hash::Hash,
    solana_rpc::transaction_notifier_interface::TransactionNotifier,
    solana_signature::Signature,
    solana_transaction::versioned::VersionedTransaction,
    solana_transaction_status::TransactionStatusMeta,
    std::sync::Arc,
};

/// This implementation of TransactionNotifier is passed to the rpc's TransactionStatusService
/// at the validator startup. TransactionStatusService invokes the notify_transaction method
/// for new transactions. The implementation in turn invokes the notify_transaction of each
/// plugin enabled with transaction notification managed by the GeyserPluginManager.
pub(crate) struct TransactionNotifierImpl {
    plugin_manager: Arc<LockFreeGeyserPluginManager>,
}

impl TransactionNotifier for TransactionNotifierImpl {
    fn notify_transaction(
        &self,
        slot: Slot,
        index: usize,
        signature: &Signature,
        message_hash: &Hash,
        is_vote: bool,
        transaction_status_meta: &TransactionStatusMeta,
        transaction: &VersionedTransaction,
    ) {
        // Correlation contract invariant: the transaction payload must always expose
        // deterministic inputs (`index`, `signature`) while `slot` is forwarded unchanged
        // as the callback argument to plugins.
        let transaction_log_info = Self::build_replica_transaction_info(
            index,
            signature,
            message_hash,
            is_vote,
            transaction_status_meta,
            transaction,
        );

        // Lock-free load of the plugin manager
        let plugin_manager = self.plugin_manager.load();

        if plugin_manager.plugins.is_empty() {
            return;
        }

        for plugin in plugin_manager.plugins.iter() {
            if !plugin.transaction_notifications_enabled() {
                continue;
            }
            match plugin.notify_transaction(
                ReplicaTransactionInfoVersions::V0_0_3(&transaction_log_info),
                slot,
            ) {
                Err(err) => {
                    error!(
                        "Failed to notify transaction, error: ({}) to plugin {}",
                        err,
                        plugin.name()
                    )
                }
                Ok(_) => {
                    trace!(
                        "Successfully notified transaction to plugin {}",
                        plugin.name()
                    );
                }
            }
        }
    }
}

impl TransactionNotifierImpl {
    pub fn new(plugin_manager: Arc<LockFreeGeyserPluginManager>) -> Self {
        Self { plugin_manager }
    }

    fn build_replica_transaction_info<'a>(
        index: usize,
        signature: &'a Signature,
        message_hash: &'a Hash,
        is_vote: bool,
        transaction_status_meta: &'a TransactionStatusMeta,
        transaction: &'a VersionedTransaction,
    ) -> ReplicaTransactionInfoV3<'a> {
        ReplicaTransactionInfoV3 {
            // Correlation contract input: stable intra-slot transaction position.
            index,
            message_hash,
            // Correlation contract input: transaction identity.
            signature,
            is_vote,
            transaction,
            transaction_status_meta,
        }
    }
}

#[cfg(test)]
mod tests {
    use {
        super::*,
        crate::geyser_plugin_manager::{GeyserPluginManager, LoadedGeyserPlugin},
        agave_geyser_plugin_interface::geyser_plugin_interface::{
            GeyserPlugin, ReplicaTransactionInfoVersions, Result,
        },
        libloading::Library,
        std::sync::{Arc, Mutex},
    };

    #[derive(Debug, Clone, PartialEq, Eq)]
    struct CapturedTxNotification {
        slot: Slot,
        index: usize,
        signature: String,
    }

    #[derive(Debug)]
    struct CapturingTransactionPlugin {
        captured: Arc<Mutex<Vec<CapturedTxNotification>>>,
    }

    impl GeyserPlugin for CapturingTransactionPlugin {
        fn name(&self) -> &'static str {
            "capturing-transaction-plugin"
        }

        fn transaction_notifications_enabled(&self) -> bool {
            true
        }

        fn notify_transaction(
            &self,
            transaction: ReplicaTransactionInfoVersions,
            slot: Slot,
        ) -> Result<()> {
            match transaction {
                ReplicaTransactionInfoVersions::V0_0_3(info) => {
                    self.captured
                        .lock()
                        .unwrap()
                        .push(CapturedTxNotification {
                            slot,
                            index: info.index,
                            signature: info.signature.to_string(),
                        });
                }
                _ => panic!("expected ReplicaTransactionInfoVersions::V0_0_3"),
            }
            Ok(())
        }
    }

    fn create_test_plugin(
        captured: Arc<Mutex<Vec<CapturedTxNotification>>>,
    ) -> LoadedGeyserPlugin {
        #[cfg(unix)]
        let library = libloading::os::unix::Library::this();
        #[cfg(windows)]
        let library = libloading::os::windows::Library::this().unwrap();

        LoadedGeyserPlugin::new(
            Library::from(library),
            Box::new(CapturingTransactionPlugin { captured }),
            None,
        )
    }

    #[test]
    fn test_build_replica_transaction_info_contains_contract_fields() {
        let index = 7;
        let signature = Signature::from([1; 64]);
        let message_hash = Hash::new_unique();
        let is_vote = false;
        let transaction_status_meta = TransactionStatusMeta::default();
        let transaction = VersionedTransaction::default();

        let replica = TransactionNotifierImpl::build_replica_transaction_info(
            index,
            &signature,
            &message_hash,
            is_vote,
            &transaction_status_meta,
            &transaction,
        );

        assert_eq!(replica.index, index);
        assert_eq!(*replica.signature, signature);
        assert_eq!(*replica.message_hash, message_hash);
    }

    #[test]
    fn test_notify_transaction_forwards_slot_index_and_signature() {
        let captured = Arc::new(Mutex::new(Vec::new()));
        let plugin = create_test_plugin(captured.clone());
        let plugin_manager = Arc::new(LockFreeGeyserPluginManager::new(GeyserPluginManager {
            plugins: vec![plugin],
        }));
        let notifier = TransactionNotifierImpl::new(plugin_manager);

        let slot = 42;
        let index = 3;
        let signature = Signature::from([2; 64]);
        let message_hash = Hash::new_unique();
        let is_vote = false;
        let transaction_status_meta = TransactionStatusMeta::default();
        let transaction = VersionedTransaction::default();

        notifier.notify_transaction(
            slot,
            index,
            &signature,
            &message_hash,
            is_vote,
            &transaction_status_meta,
            &transaction,
        );

        let captured = captured.lock().unwrap();
        assert_eq!(captured.len(), 1);
        assert_eq!(
            captured[0],
            CapturedTxNotification {
                slot,
                index,
                signature: signature.to_string(),
            }
        );
    }
}
