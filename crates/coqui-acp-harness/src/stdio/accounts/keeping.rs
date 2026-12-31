//! What an account provider of a harness described by a [`HarnessDef`] does: it lists the kinds the table makes, watches
//! a login's file for a change nobody told the host of, renews a login with the harness's own command, and says what the
//! harness reports of a plan's usage. It asks the harness's agent one question outside a session where the harness answers
//! one ([`Keeping::ask`]) and runs no agent otherwise; the sign-in of a harness that has one is its own.

use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::time::Duration;
use std::ffi::OsString;

use coqui_acp_api::guatiao::Status;
use coqui_acp_api::guatiao::library::{Object, ProviderError};
use coqui_acp_api::{
    AccountGrant, AccountKeeper, AccountModelsQuery, AccountOffer, AccountRef, AccountUsage,
    AccountUsageQuery, AccountWatch, Environment, HARNESS_LOGIN, LoginMethodInfo, ModelListing,
    ProcessSpawner, RenewReport, RenewRequest, WatchRequest,
};

use super::asking::{Asked, ask};
use super::{Applied, HarnessDef, KindDef, another_account, apply, login_usable, same_name};
use crate::ThroughSpawner;
use crate::account::{Accounts, Files, Hold, Watching};
use crate::cli;
use crate::process::Launch;

/// One question to a harness's agent: how it is started and what it is asked.
#[derive(Debug, Clone, Copy)]
pub struct Question<'a> {
    /// The program.
    pub program: &'a str,
    /// The arguments that start the agent.
    pub args: &'a [&'a str],
    /// The method it is asked, after `initialize`.
    pub method: &'a str,
    /// The longest it may take, the agent's start included.
    pub limit: Duration,
}

/// The accounts of one harness, as an account provider keeps them. One lives as long as the provider.
#[derive(Debug)]
pub struct Keeping {
    def: &'static HarnessDef,
    /// What it knows of its accounts' files, and who hears of them.
    accounts: Arc<Accounts>,
}

impl Keeping {
    /// The accounts `def` takes.
    #[must_use]
    pub fn new(def: &'static HarnessDef) -> Self {
        Self {
            def,
            accounts: Arc::new(Accounts::new()),
        }
    }

    /// What the provider offers: the kinds of `def` that provide a standard, whether the kind lists it or a setting's
    /// value picks it (a kind that provides none is made by its owner, not by a provider), `logins`, the ways to sign in, and the harness's own login as the
    /// automatic `local` account. No kind reports usage: a provider whose agent answers it says which do.
    #[must_use]
    pub fn offer(&self, logins: Vec<LoginMethodInfo>) -> AccountOffer {
        let mut offer = AccountOffer::new().with_local();
        offer.kinds = self
            .def
            .kinds
            .iter()
            .filter(|kind| kind.provides_some())
            .map(KindDef::info)
            .collect();
        offer.logins = logins;
        offer
    }

    /// The standards `account` provides, as [`provides_of`](crate::provider::provides_of) answers for what the provider
    /// offers; the automatic `local` account provides the harness's own standard.
    ///
    /// # Errors
    ///
    /// `BAD_VALUE` for an id that is not one or a kind the provider does not list.
    pub fn provides(&self, account: &AccountRef) -> Result<Vec<String>, ProviderError> {
        let own: Vec<&str> = self.def.own_standard.into_iter().collect();
        crate::provider::provides_of(&self.offer(Vec::new()), account, &own)
    }

    /// The kind `grant` is of, when the provider keeps accounts of it. Nothing of another standard is taken: a harness
    /// applies those, the provider makes its own.
    ///
    /// # Errors
    ///
    /// `BAD_VALUE` for an id that is not one or a kind the provider does not list.
    pub fn own(&self, grant: &AccountGrant) -> Result<&'static KindDef, ProviderError> {
        grant.check_id()?;
        self.def
            .kind(&grant.kind)
            .filter(|kind| kind.provides_some())
            .ok_or_else(|| ProviderError::bad_value("this provider keeps no account of that kind"))
    }

    /// The look at `grant`'s login file, which writes nothing unless `placing` puts the grant's copy where the program
    /// reads it: `None` for a kind with no file to look at.
    fn look(
        &self,
        grant: &AccountGrant,
        applied: &Applied,
        spawner: &Arc<Object<dyn ProcessSpawner>>,
        keeper: Option<Object<dyn AccountKeeper>>,
        placing: bool,
    ) -> Result<Option<Hold>, ProviderError> {
        let files = Files::new(Arc::clone(spawner));
        if applied.needs_files && !files.available() {
            return Err(ProviderError::unsupported(&alloc::format!(
                "this spawner has no private files, which a {} account needs",
                grant.kind
            )));
        }
        let (Some(watched), Some(dir)) = (applied.watched, grant.state_dir.as_deref()) else {
            return Ok(None);
        };
        let open = if placing {
            Accounts::hold
        } else {
            Accounts::observe
        };
        open(
            &self.accounts,
            files,
            keeper,
            &grant.id,
            dir,
            grant.revision,
            grant.credentials.expose(),
            vec![crate::account::Watched::new(watched.path, watched.key).usable(login_usable)],
        )
        .map(Some)
    }

    /// Starts watching `request.account`'s login file, which `poll` looks at again and again.
    ///
    /// # Errors
    ///
    /// `BAD_VALUE` as [`own`](Self::own) and for a grant the kind refuses; `UNSUPPORTED` for a kind that keeps no file a
    /// program renews, an account that holds no login yet, or a spawner with no files.
    pub fn watch(
        &self,
        request: WatchRequest,
        spawner: Object<dyn ProcessSpawner>,
        keeper: Object<dyn AccountKeeper>,
        poll: Duration,
    ) -> Result<Object<dyn AccountWatch>, ProviderError> {
        let grant = &request.account;
        let kind = self.own(grant)?;
        if !(kind.rotates && kind.state_dir) {
            return Err(ProviderError::unsupported(
                "this kind of account keeps its credential in no file that a program renews, so there is nothing to watch",
            ));
        }
        let Some(applied) = apply(self.def, grant)? else {
            return Err(ProviderError::unsupported(
                "this account has no file to watch",
            ));
        };
        let spawner = Arc::new(spawner);
        match self.look(grant, &applied, &spawner, Some(keeper), false)? {
            Some(hold) => Ok(Watching::begin(hold, poll)),
            None => Err(ProviderError::unsupported(
                "this account holds no login yet, so there is nothing to watch",
            )),
        }
    }

    /// What `query.account` has of plan usage, which is `reason`: the harness reports none.
    ///
    /// # Errors
    ///
    /// `BAD_VALUE` for an id that is not one, a kind the provider does not list, or settings the kind refuses.
    pub fn usage(
        &self,
        query: &AccountUsageQuery,
        reason: &str,
    ) -> Result<AccountUsage, ProviderError> {
        self.checked(&query.account)?;
        let mut usage = AccountUsage::unsupported(reason);
        usage.account = Some(query.account.id.clone());
        Ok(usage)
    }

    /// What the models of `query.account` are, which is unknown for `reason`: the harness lists its models in its
    /// session, not before it.
    ///
    /// # Errors
    ///
    /// `BAD_VALUE` for an id that is not one, a kind the provider does not list, or settings the kind refuses.
    pub fn models(
        &self,
        query: &AccountModelsQuery,
        reason: &str,
    ) -> Result<ModelListing, ProviderError> {
        self.checked(&query.account)?;
        Ok(ModelListing::unknown(reason))
    }

    /// Asks the harness's agent `question` as `grant`'s account, outside a session. The agent runs in the grant's folder
    /// with `environment` and what the account applies; a login it renews meanwhile is told to `keeper`.
    ///
    /// # Errors
    ///
    /// `BAD_VALUE` for an id that is not one, a kind the provider does not list, or settings the kind refuses;
    /// `UNSUPPORTED` for a login that needs a file on a spawner with none.
    pub fn ask(
        &self,
        grant: &AccountGrant,
        environment: &Environment,
        spawner: Object<dyn ProcessSpawner>,
        keeper: Object<dyn AccountKeeper>,
        question: Question<'_>,
    ) -> Result<Asked, ProviderError> {
        self.checked(grant)?;
        let applied = if grant.kind == HARNESS_LOGIN {
            None
        } else {
            apply(self.def, grant)?
        };
        let spawner = Arc::new(spawner);
        let mut launch = Launch::new(question.program).args(question.args.iter().copied());
        let ours = |name: &str| self.def.variables.iter().any(|own| same_name(own, name));
        for (name, value) in environment.iter() {
            if applied.is_none() || !ours(name.as_str()) {
                launch = launch.env(name.as_str(), value.as_str());
            }
        }
        let hold = match &applied {
            Some(applied) => {
                for (name, value) in applied.environment.expose().iter() {
                    launch = launch.env(name.as_str(), value.as_str());
                }
                launch.remove_env = self.def.variables.iter().map(OsString::from).collect();
                self.look(grant, applied, &spawner, Some(keeper), true)?
            }
            None => None,
        };
        let asked = ask(
            &ThroughSpawner::shared(Arc::clone(&spawner)),
            &launch,
            question.method,
            question.limit,
        );
        if let Some(hold) = hold {
            let _ = hold.look();
            hold.finish();
        }
        Ok(asked)
    }

    /// Checks `grant` as a call that asks about an account takes it: the harness's own login (the automatic `local`
    /// account), or an account of a kind the provider keeps and the harness applies.
    ///
    /// # Errors
    ///
    /// `BAD_VALUE` for an id that is not one, a kind the provider does not list, or settings the kind refuses.
    fn checked(&self, grant: &AccountGrant) -> Result<(), ProviderError> {
        if grant.kind == HARNESS_LOGIN {
            return grant.check_id();
        }
        self.own(grant)?;
        apply(self.def, grant)?;
        Ok(())
    }

    /// Renews the login of `request.account` with the harness's own command (`program` and the table's `renew_args`),
    /// which `limit` bounds. The login file is looked at as it is: a login that is missing, blank or another account's is
    /// `GONE`, and the grant's copy is not put back in its place.
    ///
    /// # Errors
    ///
    /// `BAD_VALUE` as [`own`](Self::own) and for a grant the kind refuses; `UNSUPPORTED` for a kind with no renewal;
    /// `GONE` for a login that is lost; `INTERNAL` when the command could not be run or failed.
    pub fn renew(
        &self,
        request: RenewRequest,
        spawner: Object<dyn ProcessSpawner>,
        program: &str,
        limit: Duration,
    ) -> Result<RenewReport, ProviderError> {
        let grant = &request.account;
        let kind = self.own(grant)?;
        let Some(applied) = apply(self.def, grant)? else {
            return Err(ProviderError::unsupported(
                "the harness's own login is the harness's to renew",
            ));
        };
        let args = match (kind.renews, self.def.renew_args) {
            (true, Some(args)) => args,
            _ => return Err(ProviderError::unsupported(kind.renew_unsupported)),
        };
        let spawner = Arc::new(spawner);
        let Some(hold) = self.look(grant, &applied, &spawner, None, false)? else {
            return Err(ProviderError::unsupported(kind.renew_unsupported));
        };
        let renewed = self.renew_with(&hold, &spawner, grant, &applied, (program, args, limit));
        hold.finish();
        renewed
    }

    fn renew_with(
        &self,
        hold: &Hold,
        spawner: &Arc<Object<dyn ProcessSpawner>>,
        grant: &AccountGrant,
        applied: &Applied,
        (program, args, limit): (&str, &[&str], Duration),
    ) -> Result<RenewReport, ProviderError> {
        let gone = |why: alloc::string::String| ProviderError::new(Status::GUATIAO_ERR_GONE, &why);
        let lost = |hold: &Hold| -> Option<alloc::string::String> {
            let found = hold.look().ok()?;
            found.lost.into_iter().next().or_else(|| hold.lost())
        };
        if let Some(why) = lost(hold) {
            return Err(gone(why));
        }
        let mut launch = Launch::new(program).args(args.iter().copied());
        for (name, value) in applied.environment.expose().iter() {
            launch = launch.env(name.as_str(), value.as_str());
        }
        launch.remove_env = self.def.variables.iter().map(OsString::from).collect();
        let done = cli::run(
            &ThroughSpawner::shared(Arc::clone(spawner)),
            &launch,
            None,
            limit,
            4096,
        )
        .map_err(|_| {
            ProviderError::new(
                Status::GUATIAO_ERR_INTERNAL,
                "the renewal's program could not be started",
            )
        })?;
        if !done.succeeded() {
            return Err(ProviderError::new(
                Status::GUATIAO_ERR_INTERNAL,
                if done.timed_out {
                    "the renewal's program did not finish in time"
                } else {
                    "the renewal's program did not succeed"
                },
            ));
        }
        Self::refuse_another_account(spawner, grant, applied)?;
        let found = hold.look()?;
        if let Some(why) = found.lost.into_iter().next().or_else(|| hold.lost()) {
            return Err(gone(why));
        }
        match found.renewed.into_iter().next_back() {
            Some((credentials, expires)) => {
                let mut report = RenewReport::default();
                report.credentials = Some(credentials);
                report.expires_at = expires;
                Ok(report)
            }
            None => Ok(RenewReport::unchanged(
                "the login is not near its end, so the harness left it as it was",
            )),
        }
    }

    /// A renewal that left the login of another account in the file is undone: the grant's copy is put back, the
    /// other login is set aside in `<file>.other`, and the renewal is refused. Only a file that says whose login it is
    /// can be told apart.
    fn refuse_another_account(
        spawner: &Arc<Object<dyn ProcessSpawner>>,
        grant: &AccountGrant,
        applied: &Applied,
    ) -> Result<(), ProviderError> {
        let Some(watched) = applied.watched else {
            return Ok(());
        };
        let credentials = grant.credentials.expose();
        let Some(kept) = credentials.get(watched.key) else {
            return Ok(());
        };
        let files = Files::new(Arc::clone(spawner));
        let Ok(Some(now)) = files.read(watched.path) else {
            return Ok(());
        };
        if another_account(kept, &now) {
            let aside = format!("{}.other", watched.path);
            // Without a place for the other login the file is left as it is: it may hold the only one that still works.
            files.write(&aside, &now)?;
            let _ = files.write(watched.path, kept);
            return Err(ProviderError::new(
                Status::GUATIAO_ERR_BAD_VALUE,
                &format!(
                    "the renewed login belongs to another account; it was set aside in {aside}"
                ),
            ));
        }
        Ok(())
    }
}
