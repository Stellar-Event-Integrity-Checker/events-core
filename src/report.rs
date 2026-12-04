//! The result of one check, and the ways to show it.
//!
//! A [`Report`] holds what was checked, how many events each source had,
//! and every finding. It can be rendered for the terminal, as JSON (for
//! programs, e.g. the API) or as Markdown (for humans, e.g. GitHub issues).

use serde::{Deserialize, Serialize};

use crate::reconcile::{Finding, FindingKind};

/// How many findings of each kind a report contains.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Summary {
    pub missing_in_rpc: usize,
    pub missing_in_meta: usize,
    pub duplicate: usize,
    pub out_of_order: usize,
}

impl Summary {
    /// Count the findings by kind.
    pub fn from_findings(findings: &[Finding]) -> Summary {
        let mut summary = Summary::default();
        for finding in findings {
            match finding.kind {
                FindingKind::MissingInRpc => summary.missing_in_rpc += 1,
                FindingKind::MissingInMeta => summary.missing_in_meta += 1,
                FindingKind::Duplicate => summary.duplicate += 1,
                FindingKind::OutOfOrder => summary.out_of_order += 1,
            }
        }
        summary
    }
}

/// Everything one `check` found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub contract_id: String,
    pub rpc_url: String,
    /// First ledger checked.
    pub from_ledger: u32,
    /// Last ledger checked (inclusive).
    pub to_ledger: u32,
    /// Transactions whose metadata was decoded.
    pub transactions_scanned: usize,
    /// Events returned by `getEvents`.
    pub rpc_events: usize,
    /// Events found in transaction metadata.
    pub meta_events: usize,
    pub summary: Summary,
    pub findings: Vec<Finding>,
}

impl Report {
    /// True when the two sources agree completely.
    pub fn is_clean(&self) -> bool {
        self.findings.is_empty()
    }
}

impl Report {
    /// A short, readable summary for the terminal.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!("contract: {}\n", self.contract_id));
        out.push_str(&format!("rpc:      {}\n", self.rpc_url));
        out.push_str(&format!(
            "ledgers:  {}..={}\n",
            self.from_ledger, self.to_ledger
        ));
        out.push_str(&format!(
            "scanned:  {} transactions, {} events from getEvents, {} events from metadata\n\n",
            self.transactions_scanned, self.rpc_events, self.meta_events
        ));
        if self.is_clean() {
            out.push_str("OK: getEvents and transaction metadata agree.\n");
            return out;
        }
        out.push_str(&format!("{} finding(s):\n", self.findings.len()));
        out.push_str(&format!(
            "  MISSING_IN_RPC   {}\n",
            self.summary.missing_in_rpc
        ));
        out.push_str(&format!(
            "  MISSING_IN_META  {}\n",
            self.summary.missing_in_meta
        ));
        out.push_str(&format!("  DUPLICATE        {}\n", self.summary.duplicate));
        out.push_str(&format!(
            "  OUT_OF_ORDER     {}\n\n",
            self.summary.out_of_order
        ));
        for f in &self.findings {
            out.push_str(&format!(
                "{:<16} ledger {}  tx {}  event index {} ({})\n    {}\n",
                f.kind.as_str(),
                f.ledger,
                f.tx_hash,
                f.event_index,
                f.event_id,
                f.detail
            ));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A finding of the given kind; the other fields do not matter here.
    fn finding(kind: FindingKind, ledger: u32, event_id: &str) -> Finding {
        Finding {
            kind,
            ledger,
            tx_hash: "aaaa000000000000000000000000000000000000000000000000000000000000".to_string(),
            event_id: event_id.to_string(),
            event_index: crate::reconcile::event_index(event_id),
            detail: "test finding".to_string(),
        }
    }

    /// A report for contract `C...` over ledgers 100..=101.
    fn report(findings: Vec<Finding>) -> Report {
        Report {
            contract_id: "CB4AKMZANAGL7VLHPWMEAUC6YYAXJPROMLBHKJNOEAMHUEYRLR2DYKAG".to_string(),
            rpc_url: "https://soroban-testnet.stellar.org".to_string(),
            from_ledger: 100,
            to_ledger: 101,
            transactions_scanned: 40,
            rpc_events: 3,
            meta_events: 4,
            summary: Summary::from_findings(&findings),
            findings,
        }
    }

    #[test]
    fn summary_counts_each_kind() {
        let findings = vec![
            finding(
                FindingKind::MissingInRpc,
                100,
                "0000000429496770560-0000000000",
            ),
            finding(
                FindingKind::MissingInRpc,
                100,
                "0000000429496770560-0000000001",
            ),
            finding(
                FindingKind::Duplicate,
                101,
                "0000000433791737856-0000000000",
            ),
        ];
        let summary = Summary::from_findings(&findings);
        assert_eq!(
            summary,
            Summary {
                missing_in_rpc: 2,
                missing_in_meta: 0,
                duplicate: 1,
                out_of_order: 0
            }
        );
    }

    #[test]
    fn report_without_findings_is_clean() {
        assert!(report(vec![]).is_clean());
        assert!(!report(vec![finding(
            FindingKind::OutOfOrder,
            100,
            "0000000429496770560-0000000000"
        )])
        .is_clean());
    }

    #[test]
    fn clean_report_text_says_ok() {
        let text = report(vec![]).to_text();
        assert!(text.contains("ledgers:  100..=101"));
        assert!(text.contains("40 transactions, 3 events from getEvents, 4 events from metadata"));
        assert!(text.contains("OK: getEvents and transaction metadata agree."));
    }

    #[test]
    fn report_text_lists_counts_and_each_finding() {
        let text = report(vec![finding(
            FindingKind::MissingInRpc,
            100,
            "0000000429496770560-0000000002",
        )])
        .to_text();
        assert!(text.contains("1 finding(s):"));
        assert!(text.contains("  MISSING_IN_RPC   1\n"));
        assert!(text.contains("MISSING_IN_RPC   ledger 100  tx aaaa"));
        assert!(text.contains("event index 2 (0000000429496770560-0000000002)"));
        assert!(text.contains("    test finding\n"));
    }
}
