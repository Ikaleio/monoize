use super::{Failure, Identity, Provider, ProviderConfig};
use crate::app::AppState;
use crate::settings::oauth::valid_endpoint;
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use openidconnect::core::{
    CoreIdToken, CoreIdTokenVerifier, CoreJsonWebKeySet, CoreJwsSigningAlgorithm as Alg,
};
use openidconnect::{ClientId, IssuerUrl, Nonce, PkceCodeChallenge, PkceCodeVerifier};
use reqwest::{RequestBuilder, Url};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::time::Duration;

type Result<T> = std::result::Result<T, Failure>;

pub(super) struct Authorization {
    pub url: Url,
    pub verifier: Option<PkceCodeVerifier>,
    pub nonce: Nonce,
    pub endpoints: Endpoints,
}

#[derive(Deserialize)]
pub(super) struct Endpoints {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    jwks_uri: Option<String>,
    #[serde(default)]
    token_endpoint_auth_methods_supported: Vec<String>,
}

async fn fetch<T: DeserializeOwned>(state: &AppState, request: RequestBuilder) -> Result<T> {
    let request = request
        .header("accept", "application/json")
        .build()
        .map_err(|_| Failure::Config)?;
    if !valid_endpoint(request.url()) {
        return Err(Failure::Config);
    }
    let mut response = state
        .gateway
        .http_clients
        .untrusted_client()
        .send_once(request, Duration::from_secs(15))
        .await
        .map_err(|_| Failure::Provider)?;
    if !response.status().is_success() {
        return Err(Failure::Provider);
    }
    let mut data = Vec::new();
    while let Some(bytes) = response.chunk().await.map_err(|_| Failure::Provider)? {
        if data.len() + bytes.len() > 1024 * 1024 {
            return Err(Failure::Provider);
        }
        data.extend_from_slice(&bytes);
    }
    serde_json::from_slice(&data).map_err(|_| Failure::Provider)
}

impl Endpoints {
    async fn load(state: &AppState, id: Provider, config: &ProviderConfig) -> Result<Self> {
        let issuer = id.issuer(config);
        let (auth, token) = match id {
            Provider::Github => (
                "https://github.com/login/oauth/authorize",
                "https://github.com/login/oauth/access_token",
            ),
            Provider::Linuxdo => (
                "https://connect.linux.do/oauth2/authorize",
                "https://connect.linux.do/oauth2/token",
            ),
            _ => {
                let discovery = format!(
                    "{}/.well-known/openid-configuration",
                    issuer.trim_end_matches('/')
                );
                let metadata: Self = fetch(state, state.http.get(discovery)).await?;
                if metadata.issuer != issuer || metadata.jwks_uri.is_none() {
                    return Err(Failure::Config);
                }
                return Ok(metadata);
            }
        };
        Ok(Self {
            issuer: issuer.into(),
            authorization_endpoint: auth.into(),
            token_endpoint: token.into(),
            jwks_uri: None,
            token_endpoint_auth_methods_supported: vec![],
        })
    }

    fn uses_basic(&self, id: Provider) -> bool {
        match id {
            Provider::Linuxdo | Provider::Telegram => true,
            Provider::Oidc => !self
                .token_endpoint_auth_methods_supported
                .iter()
                .any(|v| v == "client_secret_post"),
            _ => false,
        }
    }
}

pub(super) async fn authorize(
    state: &AppState,
    id: Provider,
    config: &ProviderConfig,
    callback: &str,
    csrf: &str,
    verify: bool,
) -> Result<Authorization> {
    let endpoints = Endpoints::load(state, id, config).await?;
    let mut url = Url::parse(&endpoints.authorization_endpoint).map_err(|_| Failure::Config)?;
    if !valid_endpoint(&url) {
        return Err(Failure::Config);
    }
    let nonce = Nonce::new_random();
    // Apple only needs the stable subject. Requesting name or email would require form_post.
    let scope = match id {
        Provider::Apple | Provider::Linuxdo => "",
        Provider::Github => "read:user",
        _ => "openid profile",
    };
    let mut query = url.query_pairs_mut();
    query
        .append_pair("response_type", "code")
        .append_pair("client_id", &config.client_id)
        .append_pair("redirect_uri", callback)
        .append_pair("state", csrf);
    if !scope.is_empty() {
        query.append_pair("scope", scope);
    }
    if endpoints.jwks_uri.is_some() {
        query.append_pair("nonce", nonce.secret());
        if verify && matches!(id, Provider::Google | Provider::Oidc) {
            query.append_pair("max_age", "0");
        }
    }
    let verifier = if id != Provider::Apple {
        let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
        query
            .append_pair("code_challenge", challenge.as_str())
            .append_pair("code_challenge_method", "S256");
        Some(verifier)
    } else {
        None
    };
    drop(query);
    Ok(Authorization {
        url,
        verifier,
        nonce,
        endpoints,
    })
}

fn apple_secret(config: &ProviderConfig) -> Result<String> {
    let mut header = Header::new(Algorithm::ES256);
    header.kid = Some(config.key_id.clone());
    let now = jiff::Timestamp::now().as_second();
    let claims = json!({"iss":config.team_id,"sub":config.client_id,"aud":"https://appleid.apple.com","iat":now,"exp":now+300});
    let key =
        EncodingKey::from_ec_pem(config.client_secret.as_bytes()).map_err(|_| Failure::Config)?;
    encode(&header, &claims, &key).map_err(|_| Failure::Config)
}

#[derive(Deserialize)]
struct Tokens {
    access_token: Option<String>,
    id_token: Option<String>,
}

pub(super) async fn exchange(
    state: &AppState,
    id: Provider,
    config: &ProviderConfig,
    authorization: Authorization,
    callback: &str,
    code: &str,
) -> Result<Identity> {
    let Authorization {
        endpoints,
        nonce,
        verifier,
        ..
    } = authorization;
    let mut form = vec![
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", callback),
    ];
    if let Some(v) = &verifier {
        form.push(("code_verifier", v.secret()));
    }
    let mut request = state.http.post(&endpoints.token_endpoint);
    let signed;
    if endpoints.uses_basic(id) {
        request = request.basic_auth(&config.client_id, Some(&config.client_secret));
    } else {
        let secret = if id == Provider::Apple {
            signed = apple_secret(config)?;
            &signed
        } else {
            &config.client_secret
        };
        form.extend([
            ("client_id", config.client_id.as_str()),
            ("client_secret", secret.as_str()),
        ]);
    }
    let tokens: Tokens = fetch(state, request.form(&form)).await?;
    let (subject, name, picture) = if let Some(jwks) = endpoints.jwks_uri {
        let raw = tokens.id_token.ok_or(Failure::Identity)?;
        let keys: CoreJsonWebKeySet = fetch(state, state.http.get(jwks)).await?;
        oidc_profile(&raw, config, &endpoints.issuer, nonce, keys)?
    } else {
        let token = tokens
            .access_token
            .filter(|s| !s.is_empty())
            .ok_or(Failure::Identity)?;
        profile(state, id, config, &token).await?
    };
    if subject.trim().is_empty() || subject.len() > 512 {
        return Err(Failure::Identity);
    }
    let display_name = name
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_default()
        .chars()
        .take(100)
        .collect();
    let picture = picture.filter(|s| {
        s.len() <= 2048 && Url::parse(s).is_ok_and(|u| u.scheme() == "https" && valid_endpoint(&u))
    });
    Ok(Identity {
        provider: id,
        issuer: endpoints.issuer,
        subject,
        display_name,
        picture,
    })
}

type Profile = (String, Option<String>, Option<String>);

fn oidc_profile(
    raw: &str,
    config: &ProviderConfig,
    issuer: &str,
    nonce: Nonce,
    keys: CoreJsonWebKeySet,
) -> Result<Profile> {
    let verifier = CoreIdTokenVerifier::new_public_client(
        ClientId::new(config.client_id.clone()),
        IssuerUrl::new(issuer.to_owned()).map_err(|_| Failure::Config)?,
        keys,
    )
    .set_allowed_algs([
        Alg::RsaSsaPkcs1V15Sha256,
        Alg::RsaSsaPssSha256,
        Alg::EcdsaP256Sha256,
        Alg::EdDsa,
    ]);
    let token = raw.parse::<CoreIdToken>().map_err(|_| Failure::Identity)?;
    let claims = token
        .claims(&verifier, &nonce)
        .map_err(|_| Failure::Identity)?;
    if claims
        .authorized_party()
        .is_some_and(|party| party.as_str() != config.client_id)
    {
        return Err(Failure::Identity);
    }
    let name = claims
        .preferred_username()
        .map(|s| s.as_str().to_string())
        .or_else(|| claims.name()?.get(None).map(|s| s.as_str().to_string()));
    let picture = claims
        .picture()
        .and_then(|p| p.get(None))
        .map(|s| s.as_str().to_string());
    Ok((claims.subject().as_str().to_owned(), name, picture))
}

async fn profile(
    state: &AppState,
    id: Provider,
    config: &ProviderConfig,
    token: &str,
) -> Result<Profile> {
    let endpoint = match id {
        Provider::Github => "https://api.github.com/user",
        Provider::Linuxdo => "https://connect.linux.do/api/user",
        _ => return Err(Failure::Config),
    };
    let data: Value = fetch(state, state.http.get(endpoint).bearer_auth(token)).await?;
    if id == Provider::Linuxdo {
        if data["active"] == false || data["silenced"] == true {
            return Err(Failure::Identity);
        }
        if data["trust_level"].as_u64().unwrap_or(0) < u64::from(config.min_trust_level) {
            return Err(Failure::Trust);
        }
    }
    let subject = match &data["id"] {
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        _ => return Err(Failure::Identity),
    };
    let name = data["login"]
        .as_str()
        .or_else(|| data["username"].as_str())
        .map(str::to_owned);
    let picture = data["avatar_url"]
        .as_str()
        .or_else(|| data["avatar_template"].as_str())
        .map(|s| s.replace("{size}", "96"));
    Ok((subject, name, picture))
}
