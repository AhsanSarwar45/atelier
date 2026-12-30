//! What an account has left. DeepSeek has no plan with limits: an account is
//! topped up and pays for what it uses.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

use chrono::Utc;
use futures::future::BoxFuture;
use serde_json::Value;

use super::program::{server, ADDRESS};
use super::signin::{login, Login};
use super::DeepSeek;
use crate::provider_cli::support::Support;
use crate::provider_cli::usage::{Balance, Breakdown, Miss, PlanUsage, Resets, Usage};
use crate::provider_cli::Account;

const WITHIN: Duration = Duration::from_secs(20);

impl Usage for DeepSeek {
    /// Every answer costs money, and the balance is one small request.
    fn max_age(&self) -> Duration {
        Duration::from_secs(15)
    }

    fn read<'a>(&'a self, account: &'a Account, folder: &'a Path) -> BoxFuture<'a, Result<PlanUsage, Miss>> {
        Box::pin(async move { Ok(left(account, folder).await?) })
    }

    fn saved(&self, _: &Path) -> Option<PlanUsage> {
        None
    }

    fn limits(&self) -> Support<()> {
        Support::No("DeepSeek accounts are paid in advance and have no limits.")
    }

    fn breakdown(&self) -> Support<dyn Breakdown> {
        Support::No("DeepSeek does not say what the balance was spent on.")
    }

    fn reset(&self) -> Support<dyn Resets> {
        Support::No("DeepSeek has no limits to reset.")
    }
}

async fn left(account: &Account, folder: &Path) -> Result<PlanUsage, String> {
    let none = PlanUsage::none(None, Utc::now().to_rfc3339());
    // The key of someone who uses another server is not for DeepSeek.
    let elsewhere = *account == Account::System && server().is_none() && std::env::var_os(ADDRESS).is_some_and(|address| !address.is_empty());
    let balances = match login(folder)? {
        _ if elsewhere => return Ok(none),
        None => return Ok(none),
        Some(Login::Key(key)) => of_key(&key).await,
        Some(Login::Browser(token)) => of_browser(&token).await,
    };
    match balances {
        Ok(balances) => Ok(PlanUsage { available: !balances.is_empty(), balances, ..none }),
        // Only a new sign-in changes that.
        Err(Unread::SignIn) => Ok(none),
        Err(Unread::Failed(why)) => Err(why),
    }
}

enum Unread {
    /// DeepSeek does not accept the sign-in.
    SignIn,
    Failed(String),
}

impl From<String> for Unread {
    fn from(why: String) -> Self {
        Unread::Failed(why)
    }
}

async fn of_key(key: &str) -> Result<Vec<Balance>, Unread> {
    let address = server().unwrap_or_else(|| "https://api.deepseek.com".into());
    let answer = ask(client()?.get(format!("{address}/user/balance")).bearer_auth(key)).await?;
    Ok(added([&answer["balance_infos"]], "total_balance")?)
}

/// The request the harness itself makes for a sign-in in the browser.
async fn of_browser(token: &str) -> Result<Vec<Balance>, Unread> {
    let address = server().unwrap_or_else(|| "https://platform.deepseek.com".into());
    let request = client()?.get(format!("{address}/api/v0/users/get_user_summary")).header("x-dsh-auth-token", token);
    let answer = ask(request.header("x-client-platform", "web").header("x-client-version", "1").header("x-client-locale", "en_US")).await?;
    // The harness knows an expired sign-in by this code.
    if answer["code"] == 40003 {
        return Err(Unread::SignIn);
    }
    if answer["code"] != 0 || answer["data"]["biz_code"] != 0 {
        return Err(Unread::Failed(UNREADABLE.into()));
    }
    let summary = &answer["data"]["biz_data"];
    Ok(added([&summary["normal_wallets"], &summary["bonus_wallets"]], "balance")?)
}

fn client() -> Result<&'static reqwest::Client, String> {
    static CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
    CLIENT.get_or_init(|| reqwest::Client::builder().timeout(WITHIN).build().map_err(|error| error.to_string())).as_ref().map_err(Clone::clone)
}

async fn ask(request: reqwest::RequestBuilder) -> Result<Value, Unread> {
    let answer = request.send().await.map_err(|_| "DeepSeek could not be reached.".to_string())?;
    match answer.status() {
        status if status == 401 => Err(Unread::SignIn),
        status if !status.is_success() => Err(Unread::Failed(format!("DeepSeek answered with an error ({}).", status.as_u16()))),
        _ => answer.json().await.map_err(|_| Unread::Failed(UNREADABLE.into())),
    }
}

const UNREADABLE: &str = "Couldn't read DeepSeek's answer about the balance.";

/// What the wallets hold together, by currency. An amount is a decimal in a
/// string.
fn added<const N: usize>(wallets: [&Value; N], amount: &str) -> Result<Vec<Balance>, String> {
    let mut sums: BTreeMap<&str, f64> = BTreeMap::new();
    for wallet in wallets.into_iter().filter(|list| !list.is_null()) {
        for one in wallet.as_array().ok_or(UNREADABLE)? {
            let left = one[amount].as_str().and_then(|text| text.trim().parse::<f64>().ok()).or_else(|| one[amount].as_f64());
            let left = left.filter(|left| left.is_finite()).ok_or(UNREADABLE)?;
            *sums.entry(one["currency"].as_str().ok_or(UNREADABLE)?).or_default() += left;
        }
    }
    let mut balances: Vec<_> = sums.into_iter().map(|(currency, left)| Balance { left, currency: currency.into() }).collect();
    // An account has a wallet for each currency, and most are empty.
    if balances.iter().any(|balance| balance.left != 0.0) {
        balances.retain(|balance| balance.left != 0.0);
    } else {
        balances.truncate(1);
    }
    Ok(balances)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn balances(wallets: [&Value; 2]) -> Vec<(f64, String)> {
        added(wallets, "balance").unwrap().into_iter().map(|balance| (balance.left, balance.currency)).collect()
    }

    #[test]
    fn a_bonus_counts_and_an_empty_wallet_is_left_out() {
        let paid = json!([{"currency": "CNY", "balance": "0E-16"}, {"currency": "USD", "balance": "7.00"}]);
        let bonus = json!([{"currency": "USD", "balance": "0.25"}]);
        assert_eq!(balances([&paid, &bonus]), [(7.25, "USD".into())]);
    }

    #[test]
    fn an_account_with_nothing_left_has_a_balance_of_zero() {
        let paid = json!([{"currency": "CNY", "balance": "0.00"}, {"currency": "USD", "balance": "0.00"}]);
        assert_eq!(balances([&paid, &Value::Null]), [(0.0, "CNY".into())]);
        assert!(balances([&json!([]), &Value::Null]).is_empty());
    }

    #[test]
    fn an_amount_that_is_no_number_is_not_shown_as_zero() {
        assert!(added([&json!([{"currency": "USD", "balance": "lots"}])], "balance").is_err());
        assert!(added([&json!([{"currency": "USD"}])], "balance").is_err());
    }
}
