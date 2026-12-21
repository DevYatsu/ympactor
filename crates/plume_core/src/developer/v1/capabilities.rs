use plist::Dictionary;
use serde::Deserialize;
use serde_json::json;

use super::{DeveloperSession, RequestType};
use crate::developer_endpoint;

use crate::Error;
use std::collections::HashSet;

const FREE_DEVELOPER_ACCOUNT_UNALLOWED_CAPABILITIES: &[&str] = &[
    "AUTOFILL_CREDENTIAL_PROVIDER",
    "APPLE_ID_AUTH",
    "NETWORK_SLICING",
    "MERCHANT_ACCESSIBILITY_CONTROL",
    "ICLOUD",
    "ICLOUD_EXTENDED_SHARE_ACCESS",
    "IN_APP_PURCHASE",
    "JOURNALING_SUGGESTIONS",
    "MDM_MANAGED_ASSOCIATED_DOMAINS",
];

impl DeveloperSession {
    pub async fn v1_list_capabilities(&self, team: &String) -> Result<CapabilitiesResponse, Error> {
        let endpoint = developer_endpoint!("/v1/capabilities");

        let body = json!({
            "teamId": team,
            "urlEncodedQueryParams": "filter[platform]=IOS"
        });

        let response = self
            .v1_send_request(&endpoint, Some(body), Some(RequestType::Get))
            .await?;
        let response_data: CapabilitiesResponse = serde_json::from_value(response)?;

        Ok(response_data)
    }

    pub async fn v1_request_capabilities_for_entitlements(
        &self,
        team: &String,
        id: &String,
        entitlements: &Dictionary,
        is_free_team: bool,
    ) -> Result<(), Error> {
        let capabilities = self.v1_list_capabilities(team).await?.data;
        let entitlement_keys: HashSet<&str> = entitlements.keys().map(|k| k.as_str()).collect();

        let basic = matching_capabilities(&capabilities, &entitlement_keys, false);
        let requested = if is_free_team {
            basic.clone()
        } else {
            matching_capabilities(&capabilities, &entitlement_keys, true)
        };

        match self.v1_update_app_id(team, id, requested.clone()).await {
            // Some paid capabilities need setup in the developer portal. The update is all or
            // nothing, so do without them rather than failing the install.
            Err(e) if requested != basic => {
                log::warn!("Failed to enable paid capabilities for {id}: {e}");
                self.v1_update_app_id(team, id, basic).await?;
            }
            result => {
                result?;
            }
        }

        Ok(())
    }
}

/// IDs of the capabilities that cover any of the entitlements.
fn matching_capabilities(
    capabilities: &[Capability],
    entitlement_keys: &HashSet<&str>,
    include_paid: bool,
) -> Vec<String> {
    capabilities
        .iter()
        .filter(|cap| {
            include_paid
                || !FREE_DEVELOPER_ACCOUNT_UNALLOWED_CAPABILITIES.contains(&cap.id.as_str())
        })
        .filter(|cap| {
            cap.attributes.entitlements.as_ref().is_some_and(|e| {
                e.iter()
                    .any(|e| entitlement_keys.contains(e.profile_key.as_str()))
            })
        })
        .map(|cap| cap.id.clone())
        .collect()
}

#[allow(dead_code)]
#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CapabilitiesResponse {
    pub data: Vec<Capability>,
}

#[allow(dead_code)]
#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Capability {
    pub id: String,
    pub attributes: CapabilityAttributes,
}

#[allow(dead_code)]
#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityAttributes {
    pub entitlements: Option<Vec<CapabilityEntitlement>>,
    pub supports_wildcard: bool,
}

#[allow(dead_code)]
#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityEntitlement {
    pub profile_key: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paid_capabilities_are_only_matched_for_paid_teams() {
        let capabilities: CapabilitiesResponse = serde_json::from_value(json!({"data": [
            {"id": "ICLOUD", "attributes": {
                "entitlements": [{"profileKey": "icloud"}], "supportsWildcard": false}},
            {"id": "APP_GROUPS", "attributes": {
                "entitlements": [{"profileKey": "groups"}], "supportsWildcard": false}},
            {"id": "UNUSED", "attributes": {
                "entitlements": [{"profileKey": "other"}], "supportsWildcard": false}},
        ]}))
        .unwrap();
        let keys = HashSet::from(["icloud", "groups"]);

        assert_eq!(
            matching_capabilities(&capabilities.data, &keys, false),
            ["APP_GROUPS"]
        );
        assert_eq!(
            matching_capabilities(&capabilities.data, &keys, true),
            ["ICLOUD", "APP_GROUPS"]
        );
    }
}
