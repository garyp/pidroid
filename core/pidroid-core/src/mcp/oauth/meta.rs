//! The non-secret details an MCP sign-in keeps in its credential's `meta` (design, "The
//! credential"): where it renews, which client it is, and for which server. Never a token.

use std::collections::BTreeMap;

/// How PiDroid identified itself to the authorization server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Registration {
    /// A client id the user entered (`auth.clientId`).
    Preset,
    /// PiDroid's Client ID Metadata Document URL.
    Cimd,
    /// A client registered through Dynamic Client Registration.
    Dcr,
}

impl Registration {
    /// The value stored under `registration`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Preset => "preset",
            Self::Cimd => "cimd",
            Self::Dcr => "dcr",
        }
    }

    /// The registration named `name`.
    pub fn parse(name: &str) -> Option<Self> {
        [Self::Preset, Self::Cimd, Self::Dcr]
            .into_iter()
            .find(|r| r.name() == name)
    }
}

/// An MCP sign-in's `meta`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpMeta {
    /// The authorization server's issuer, as its metadata lists it.
    pub issuer: String,
    /// Where the tokens are renewed.
    pub token_endpoint: String,
    pub client_id: String,
    pub registration: Registration,
    /// The redirect URI registered or listed for this client.
    pub redirect_uri: String,
    /// The protected resource the tokens are for.
    pub resource: String,
    /// The MCP server URL the sign-in was for.
    pub server_url: String,
    /// The sign-in page's host as the confirm sheet showed it (`Sign in to <server> at
    /// <host>?`): the authorize endpoint's, with a port that is not the scheme's default.
    /// Settings' `Signed in at <host>` shows it, so both name the host the user confirmed.
    pub shown_host: String,
}

const ISSUER: &str = "issuer";
const TOKEN_ENDPOINT: &str = "tokenEndpoint";
const CLIENT_ID: &str = "clientId";
const REGISTRATION: &str = "registration";
const REDIRECT_URI: &str = "redirectUri";
const RESOURCE: &str = "resource";
const SERVER_URL: &str = "serverUrl";
const SHOWN_HOST: &str = "shownHost";

impl McpMeta {
    /// The credential's `meta` map.
    pub fn to_map(&self) -> BTreeMap<String, String> {
        [
            (ISSUER, self.issuer.as_str()),
            (TOKEN_ENDPOINT, self.token_endpoint.as_str()),
            (CLIENT_ID, self.client_id.as_str()),
            (REGISTRATION, self.registration.name()),
            (REDIRECT_URI, self.redirect_uri.as_str()),
            (RESOURCE, self.resource.as_str()),
            (SERVER_URL, self.server_url.as_str()),
            (SHOWN_HOST, self.shown_host.as_str()),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect()
    }

    /// The details in `map`; `None` when a key is missing or `registration` is not one this
    /// build knows. Other keys are ignored.
    pub fn from_map(map: &BTreeMap<String, String>) -> Option<Self> {
        let get = |k: &str| map.get(k).cloned();
        Some(Self {
            issuer: get(ISSUER)?,
            token_endpoint: get(TOKEN_ENDPOINT)?,
            client_id: get(CLIENT_ID)?,
            registration: Registration::parse(map.get(REGISTRATION)?)?,
            redirect_uri: get(REDIRECT_URI)?,
            resource: get(RESOURCE)?,
            server_url: get(SERVER_URL)?,
            shown_host: get(SHOWN_HOST)?,
        })
    }
}
