use std::collections::HashMap;

use plist::{Dictionary, Value};
use serde::Deserialize;
use tokio::sync::Mutex;

use crate::Error;

use super::{DeveloperSession, QHResponseMeta};
use crate::developer::strip_invalid_chars;
use crate::developer_endpoint;

/// The groups of each team, listed once per session.
pub(crate) type KnownAppGroups = Mutex<HashMap<String, Vec<ApplicationGroup>>>;

/// An app and its extensions share groups and are registered at the same time, so only one
/// of them may look for a group and create it: Apple refuses to create a group twice.
async fn ensure_app_group(
    known: &KnownAppGroups,
    team_id: &str,
    identifier: &str,
    list: impl AsyncFn() -> Result<Vec<ApplicationGroup>, Error>,
    add: impl AsyncFn() -> Result<ApplicationGroup, Error>,
) -> Result<ApplicationGroup, Error> {
    let find = |groups: &[ApplicationGroup]| {
        let group = groups.iter().find(|group| group.identifier == identifier);
        group.cloned()
    };

    let mut known = known.lock().await;
    if !known.contains_key(team_id) {
        known.insert(team_id.to_string(), list().await?);
    }
    let groups = known.entry(team_id.to_string()).or_default();
    if let Some(group) = find(groups) {
        return Ok(group);
    }
    match add().await {
        Ok(group) => {
            groups.push(group.clone());
            Ok(group)
        }
        // Another install or refresh may have created it since the groups were listed.
        Err(error @ Error::DeveloperApi { .. }) => {
            *groups = list().await?;
            find(groups).ok_or(error)
        }
        Err(error) => Err(error),
    }
}

impl DeveloperSession {
    pub async fn qh_list_app_groups(&self, team_id: &String) -> Result<AppGroupsResponse, Error> {
        let endpoint = developer_endpoint!("/QH65B2/ios/listApplicationGroups.action");

        let mut body = Dictionary::new();
        body.insert("teamId".to_string(), Value::String(team_id.clone()));

        let response = self.qh_send_request(&endpoint, Some(body)).await?;
        let response_data: AppGroupsResponse = plist::from_value(&Value::Dictionary(response))?;

        Ok(response_data)
    }

    pub async fn qh_add_app_group(
        &self,
        team_id: &String,
        name: &String,
        identifier: &String,
    ) -> Result<AppGroupResponse, Error> {
        let endpoint = developer_endpoint!("/QH65B2/ios/addApplicationGroup.action");

        let mut body = Dictionary::new();
        body.insert("teamId".to_string(), Value::String(team_id.clone()));
        body.insert("name".to_string(), Value::String(strip_invalid_chars(name)));
        body.insert("identifier".to_string(), Value::String(identifier.clone()));

        let response = self.qh_send_request(&endpoint, Some(body)).await?;
        let response_data: AppGroupResponse = plist::from_value(&Value::Dictionary(response))?;

        Ok(response_data)
    }

    pub async fn qh_ensure_app_group(
        &self,
        team_id: &String,
        name: &String,
        identifier: &String,
    ) -> Result<ApplicationGroup, Error> {
        let list = async || {
            let response = self.qh_list_app_groups(team_id).await?;
            Ok(response.application_group_list)
        };
        let add = async || {
            let response = self.qh_add_app_group(team_id, name, identifier).await?;
            Ok(response.application_group)
        };
        ensure_app_group(&self.app_groups, team_id, identifier, list, add).await
    }

    pub async fn qh_assign_app_group(
        &self,
        team_id: &String,
        app_id_id: &String,
        app_group_ids: &Vec<String>,
    ) -> Result<QHResponseMeta, Error> {
        let endpoint = developer_endpoint!("/QH65B2/ios/assignApplicationGroupToAppId.action");

        let mut body = Dictionary::new();
        body.insert("teamId".to_string(), Value::String(team_id.clone()));
        body.insert("appIdId".to_string(), Value::String(app_id_id.clone()));
        body.insert(
            "applicationGroups".to_string(),
            Value::Array(
                app_group_ids
                    .iter()
                    .map(|s| Value::String(s.clone()))
                    .collect(),
            ),
        );

        let response = self.qh_send_request(&endpoint, Some(body)).await?;
        let response_data: QHResponseMeta = plist::from_value(&Value::Dictionary(response))?;

        Ok(response_data)
    }
}

#[allow(dead_code)]
#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AppGroupsResponse {
    pub application_group_list: Vec<ApplicationGroup>,
    #[serde(flatten)]
    pub meta: QHResponseMeta,
}

#[allow(dead_code)]
#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct AppGroupResponse {
    pub application_group: ApplicationGroup,
    #[serde(flatten)]
    pub meta: QHResponseMeta,
}

#[allow(dead_code)]
#[derive(Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ApplicationGroup {
    pub application_group: String, // this is the actual identifier
    pub name: String,
    pub status: String,
    prefix: String,
    pub identifier: String, // this is the group.identifier
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use super::*;

    /// Apple's side: it answers later, and refuses to create a group twice.
    #[derive(Default)]
    struct Server {
        groups: RefCell<Vec<ApplicationGroup>>,
        lists: Cell<usize>,
    }

    impl Server {
        async fn list(&self) -> Result<Vec<ApplicationGroup>, Error> {
            self.lists.set(self.lists.get() + 1);
            let groups = self.groups.borrow().clone();
            tokio::task::yield_now().await;
            Ok(groups)
        }

        async fn add(&self, identifier: &str) -> Result<ApplicationGroup, Error> {
            tokio::task::yield_now().await;
            let mut groups = self.groups.borrow_mut();
            if identifier == "group.taken" || groups.iter().any(|g| g.identifier == identifier) {
                return Err(Error::DeveloperApi {
                    url: String::new(),
                    result_code: 35,
                    http_code: Some(200),
                    message: format!("'{identifier}' is not available"),
                });
            }
            groups.push(group(identifier));
            Ok(group(identifier))
        }

        async fn ensure(
            &self,
            known: &KnownAppGroups,
            identifier: &str,
        ) -> Result<ApplicationGroup, Error> {
            let add = async || self.add(identifier).await;
            ensure_app_group(known, "TEAM", identifier, async || self.list().await, add).await
        }
    }

    fn group(identifier: &str) -> ApplicationGroup {
        ApplicationGroup {
            application_group: format!("id of {identifier}"),
            name: String::new(),
            status: String::new(),
            prefix: String::new(),
            identifier: identifier.to_string(),
        }
    }

    fn run(test: impl Future<Output = ()>) {
        tokio::runtime::Runtime::new().unwrap().block_on(test);
    }

    #[test]
    fn extensions_that_share_a_group_create_it_once() {
        run(async {
            let (server, known) = (Server::default(), KnownAppGroups::default());
            let (a, b, c) = futures::future::join3(
                server.ensure(&known, "group.a"),
                server.ensure(&known, "group.a"),
                server.ensure(&known, "group.b"),
            )
            .await;
            assert_eq!(a.unwrap().application_group, "id of group.a");
            assert_eq!(b.unwrap().application_group, "id of group.a");
            assert_eq!(c.unwrap().application_group, "id of group.b");
            assert_eq!(server.lists.get(), 1);
        });
    }

    #[test]
    fn a_group_created_by_another_session_is_found() {
        run(async {
            let (server, known) = (Server::default(), KnownAppGroups::default());
            server.ensure(&known, "group.a").await.unwrap();
            server.groups.borrow_mut().push(group("group.b"));
            server.ensure(&known, "group.b").await.unwrap();
        });
    }

    #[test]
    fn a_group_of_another_team_is_still_an_error() {
        run(async {
            let (server, known) = (Server::default(), KnownAppGroups::default());
            let error = server.ensure(&known, "group.taken").await.unwrap_err();
            assert!(error.to_string().contains("not available"));
        });
    }
}
