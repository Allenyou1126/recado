//! Build-time OpenAPI 3.1 descriptions. Inputs are derived from the actual
//! deserializers; projections model only data the caller is allowed to see.
use crate::{
    admin::*,
    comments::{
        Batch,
        manage::{Modification, NewRule},
        submit::Create,
    },
};
use recado_db::{Role, Status, comments::Count};
use schemars::{JsonSchema, SchemaGenerator, generate::SchemaSettings};
use serde_json::{Value, json};

pub fn documents() -> [(&'static str, Value); 2] {
    [("public", public()), ("admin", management())]
}
fn reference(name: &str) -> Value {
    json!({"$ref":format!("#/components/schemas/{name}")})
}
fn string() -> Value {
    json!({"type":"string"})
}
fn boolean() -> Value {
    json!({"type":"boolean"})
}
fn nullable() -> Value {
    json!({"type":["string","null"]})
}
fn id() -> Value {
    json!({"type":"string","format":"uuid"})
}
fn time() -> Value {
    json!({"type":"string","format":"date-time"})
}
fn object(fields: Value) -> Value {
    let required = fields.as_object().unwrap().keys().collect::<Vec<_>>();
    json!({"type":"object","properties":fields,"required":required})
}
fn items(item: Value) -> Value {
    object(json!({"items":{"type":"array","items":item}}))
}
fn page(item: Value) -> Value {
    object(json!({"items":{"type":"array","items":item},"nextCursor":nullable()}))
}
fn query(name: &str, schema: Value) -> Value {
    json!({"name":name,"in":"query","schema":schema,"required":name=="pageId"})
}
fn response(body: Value) -> Value {
    json!({"description":"Success","content":{"application/json":{"schema":body}}})
}
struct Api {
    doc: Value,
    schemas: SchemaGenerator,
}
impl Api {
    fn new(title: &str) -> Self {
        let mut settings = SchemaSettings::draft2020_12();
        settings.definitions_path = "/components/schemas".into();
        let schemas = settings.into_generator();
        let doc = json!({"openapi":"3.1.0","info":{"title":title,"version":env!("CARGO_PKG_VERSION")},"paths":{},"components":{"schemas":{
            "Problem":object(json!({"type":string(),"code":string(),"title":string(),"status":{"type":"integer"}}))
        }}});
        Self { doc, schemas }
    }
    fn schema<T: JsonSchema>(&mut self) -> Value {
        json!(self.schemas.subschema_for::<T>())
    }
    fn define(&mut self, key: &str, schema: Value) -> Value {
        self.doc["components"]["schemas"][key] = schema;
        reference(key)
    }
    fn finish(mut self) -> Value {
        let definitions = self.schemas.take_definitions(true);
        self.doc["components"]["schemas"]
            .as_object_mut()
            .unwrap()
            .extend(definitions);
        self.doc
    }
    fn route(
        &mut self,
        method: &str,
        path: &str,
        name: &str,
        input: Value,
        code: u16,
        body: Value,
    ) -> &mut Value {
        let private =
            path.starts_with("/admin/") || matches!(path, "/auth/session" | "/auth/logout");
        let mut params = vec![];
        for field in path
            .split('/')
            .filter_map(|s| s.strip_prefix('{')?.strip_suffix('}'))
        {
            params.push(json!({"name":field,"in":"path","required":true,"schema":id()}));
        }
        if private && method != "get" {
            params.push(
                json!({"name":"X-CSRF-Token","in":"header","required":true,"schema":string()}),
            )
        }
        let mut op = json!({"operationId":name,"parameters":params,"responses":{"default":{"description":"Request failed","content":{"application/problem+json":{"schema":reference("Problem")}}}}});
        op["responses"][code.to_string()] = if body.is_null() {
            json!({"description":if code==303{"Redirect"}else{"No content"}})
        } else {
            response(body)
        };
        if private {
            op["security"] = json!([{"session":[]}]);
        }
        if !input.is_null() {
            op["requestBody"] =
                json!({"required":true,"content":{"application/json":{"schema":input}}});
        }
        let slot = &mut self.doc["paths"][format!("/api/v1{path}")][method];
        *slot = op;
        slot
    }
}
fn public() -> Value {
    let mut api = Api::new("Recado Public API");
    let author = api.define(
        "PublicAuthor",
        object(
            json!({"name":string(),"label":nullable(),"avatar":nullable(),"website":nullable()}),
        ),
    );
    let ast = object(
        json!({"type":{"const":"root"},"children":{"type":"array","items":{"type":"object","additionalProperties":true}}}),
    );
    let comment=api.define("Comment",object(json!({"id":id(),"pageId":string(),"url":nullable(),"author":author,"rootId":nullable(),"replyToId":nullable(),"replyToUnavailable":boolean(),"createdAt":time(),"editedAt":nullable(),"deleted":{"const":false},"content":{"oneOf":[string(),ast]}})));
    let device = api.schema::<recado_db::client_info::Device>();
    let fields = &mut api.doc["components"]["schemas"]["Comment"]["properties"];
    fields["device"] = device;
    fields["location"] = string();
    let deleted = api.define(
        "Deleted",
        object(json!({"id":id(),"pageId":string(),"deleted":{"const":true}})),
    );
    let row = json!({"oneOf":[comment,deleted]});
    let thread = api.define(
        "Thread",
        json!({"allOf":[row,{"type":"object","properties":{"replies":page(comment.clone())}}]}),
    );
    let format = query(
        "format",
        json!({"type":"string","enum":["markdown","mdast","hast","html"],"default":"html"}),
    );
    let order = json!({"type":"string","enum":["oldest","newest"]});
    let paging = vec![
        format.clone(),
        query("limit", json!({"type":"integer","minimum":1,"maximum":100})),
        query("cursor", string()),
        query("sort", order.clone()),
    ];
    let base = "/sites/{site}/comments";
    let params =
        &mut api.route("get", base, "listComments", Value::Null, 200, page(thread))["parameters"];
    params
        .as_array_mut()
        .unwrap()
        .extend(paging.clone().into_iter().chain([
            query("pageId", string()),
            query(
                "replyLimit",
                json!({"type":"integer","minimum":0,"maximum":20}),
            ),
            query("replySort", order),
        ]));
    let create = api.schema::<Create>();
    let post = api.route("post", base, "createComment", create, 201, comment.clone());
    post["parameters"]
        .as_array_mut()
        .unwrap()
        .push(format.clone());
    post["responses"]["202"] = response(object(json!({"status":{"const":"pending"}})));
    api.route(
        "get",
        &format!("{base}/{{id}}"),
        "getComment",
        Value::Null,
        200,
        row,
    )["parameters"]
        .as_array_mut()
        .unwrap()
        .push(format);
    api.route(
        "get",
        &format!("{base}/{{id}}/replies"),
        "listReplies",
        Value::Null,
        200,
        page(comment.clone()),
    )["parameters"]
        .as_array_mut()
        .unwrap()
        .extend(paging.clone());
    api.route(
        "get",
        &format!("{base}/latest"),
        "latestComments",
        Value::Null,
        200,
        page(comment),
    )["parameters"]
        .as_array_mut()
        .unwrap()
        .extend(
            paging
                .into_iter()
                .chain([query("includeReplies", boolean())]),
        );
    let batch = api.schema::<Batch>();
    let count = api.schema::<Count>();
    api.route(
        "post",
        &format!("{base}/count"),
        "countComments",
        batch,
        200,
        items(count),
    );
    api.finish()
}
fn management() -> Value {
    let mut api = Api::new("Recado Management API");
    api.doc["components"]["securitySchemes"] =
        json!({"session":{"type":"apiKey","in":"cookie","name":"recado_session"}});
    let role = api.schema::<Role>();
    let status = api.schema::<Status>();
    let settings = api.schema::<recado_core::Settings>();
    let session = api.define(
        "Session",
        object(json!({"id":id(),"name":string(),"csrfToken":string(),"canCreate":boolean()})),
    );
    let site = api.define(
        "Site",
        object(json!({"id":id(),"name":string(),"role":role,"settings":settings})),
    );
    let summary = api.define(
        "SiteSummary",
        object(json!({"id":id(),"name":string(),"role":role})),
    );
    let mut member = object(json!({"id":id(),"name":string(),"role":role,"label":nullable()}));
    member["properties"]["notifications"] = api.schema::<Preferences>();
    let member = api.define("Member", member);
    let email = api.define("Address", object(json!({"id":id(),"email":string()})));
    let rule=api.define("Rule",object(json!({"id":id(),"kind":{"type":"string","enum":["ip","email","keyword","regex"]},"pattern":string(),"action":{"type":"string","enum":["review","reject"]}})));
    let comment=api.define("AdminComment",object(json!({"id":id(),"pageId":string(),"url":nullable(),"rootId":nullable(),"replyToId":nullable(),"content":string(),"status":status,"ip":nullable(),"userAgent":nullable(),"notifyOnReply":boolean(),"author":object(json!({"name":string(),"email":nullable(),"website":nullable()})),"createdAt":time(),"editedAt":nullable(),"deletedAt":nullable()})));
    let device = api.schema::<Option<recado_db::client_info::Device>>();
    let location = api.schema::<Option<recado_db::client_info::Location>>();
    let admin_comment = &mut api.doc["components"]["schemas"]["AdminComment"];
    admin_comment["properties"]["device"] = device;
    admin_comment["properties"]["location"] = location;
    admin_comment["required"]
        .as_array_mut()
        .unwrap()
        .extend([json!("device"), json!("location")]);
    let invite = api.define("Invite", object(json!({"id":id(),"expiresAt":time()})));
    let none = Value::Null;
    macro_rules! endpoint {
        ($method:literal,$path:literal,$name:literal,$input:ty,$code:literal,$out:expr) => {{
            let body = api.schema::<$input>();
            api.route($method, $path, $name, body, $code, $out)
        }};
    }
    api.route(
        "get",
        "/auth/login",
        "login",
        none.clone(),
        303,
        none.clone(),
    )["parameters"]
        .as_array_mut()
        .unwrap()
        .push(query("returnTo", string()));
    let cb = api.route(
        "get",
        "/auth/callback",
        "callback",
        none.clone(),
        303,
        none.clone(),
    );
    for field in ["code", "state"] {
        cb["parameters"]
            .as_array_mut()
            .unwrap()
            .push(json!({"name":field,"in":"query","required":true,"schema":string()}))
    }
    api.route(
        "get",
        "/auth/session",
        "session",
        none.clone(),
        200,
        session,
    );
    api.route(
        "post",
        "/auth/logout",
        "logout",
        none.clone(),
        204,
        none.clone(),
    );
    api.route(
        "get",
        "/admin/me/emails",
        "emails",
        none.clone(),
        200,
        items(email.clone()),
    );
    endpoint!("post", "/admin/me/emails", "bindEmail", Email, 201, email);
    api.route(
        "delete",
        "/admin/me/emails/{id}",
        "unbindEmail",
        none.clone(),
        204,
        none.clone(),
    );
    api.route(
        "get",
        "/admin/sites",
        "sites",
        none.clone(),
        200,
        items(summary),
    );
    endpoint!(
        "post",
        "/admin/sites",
        "createSite",
        NewSite,
        201,
        site.clone()
    );
    api.route(
        "get",
        "/admin/sites/{site}",
        "site",
        none.clone(),
        200,
        site.clone(),
    );
    endpoint!(
        "put",
        "/admin/sites/{site}",
        "configureSite",
        Configuration,
        200,
        site
    );
    endpoint!(
        "delete",
        "/admin/sites/{site}",
        "deleteSite",
        Confirmation,
        204,
        none.clone()
    );
    api.route(
        "get",
        "/admin/sites/{site}/members",
        "members",
        none.clone(),
        200,
        items(member),
    );
    endpoint!(
        "patch",
        "/admin/sites/{site}/members/{user}",
        "label",
        Label,
        204,
        none.clone()
    );
    api.route(
        "delete",
        "/admin/sites/{site}/members/{user}",
        "removeMember",
        none.clone(),
        204,
        none.clone(),
    );
    endpoint!(
        "put",
        "/admin/sites/{site}/notifications",
        "preferences",
        Preferences,
        204,
        none.clone()
    );
    endpoint!(
        "post",
        "/admin/sites/{site}/transfer",
        "transfer",
        Transfer,
        204,
        none.clone()
    );
    api.route(
        "get",
        "/admin/sites/{site}/invites",
        "invites",
        none.clone(),
        200,
        items(invite),
    );
    api.route(
        "post",
        "/admin/sites/{site}/invites",
        "invite",
        none.clone(),
        201,
        object(json!({"id":id(),"expiresAt":time(),"token":string()})),
    );
    api.route(
        "delete",
        "/admin/sites/{site}/invites/{id}",
        "revoke",
        none.clone(),
        204,
        none.clone(),
    );
    endpoint!(
        "post",
        "/admin/invites/accept",
        "accept",
        Accept,
        200,
        object(json!({"siteId":id()}))
    );
    let privacy = api.schema::<recado_db::privacy::PrivacyReport>();
    endpoint!(
        "post",
        "/admin/sites/{site}/privacy",
        "maintainPrivacy",
        recado_db::privacy::PrivacyRequest,
        200,
        privacy
    );
    let document = api.schema::<recado_db::exchange::Document>();
    let report = api.schema::<recado_db::exchange::Report>();
    endpoint!(
        "post",
        "/admin/sites/{site}/export",
        "exportSite",
        recado_db::exchange::Options,
        200,
        document
    );
    endpoint!(
        "post",
        "/admin/sites/{site}/import",
        "importSite",
        crate::exchange::ImportRequest,
        200,
        report
    );
    let count = api.schema::<Count>();
    let mut search_page = page(comment);
    search_page["properties"]["pageCounts"] = json!({"anyOf":[count,{"type":"null"}]});
    search_page["required"]
        .as_array_mut()
        .unwrap()
        .push(json!("pageCounts"));
    let search = api.route(
        "get",
        "/admin/sites/{site}/comments",
        "search",
        none.clone(),
        200,
        search_page,
    );
    for (field, schema) in [
        ("q", string()),
        ("pageId", string()),
        ("status", status),
        ("deleted", boolean()),
        ("limit", json!({"type":"integer"})),
        ("cursor", string()),
    ] {
        search["parameters"]
            .as_array_mut()
            .unwrap()
            .push(json!({"name":field,"in":"query","schema":schema}));
    }
    let webhook=api.define("Webhook",object(json!({"id":id(),"url":string(),"enabled":boolean(),"sensitive":boolean(),"events":{"type":"array","items":string()}})));
    let hooks = api.define(
        "WebhookList",
        object(json!({"items":{"type":"array","items":webhook},"enabled":boolean()})),
    );
    let protection=api.define("ProtectionOverview",object(json!({"enabled":boolean(),"unreadable":boolean(),"turnstile":boolean(),"akismet":boolean(),"blog":nullable()})));
    api.route(
        "get",
        "/admin/sites/{site}/webhooks",
        "webhooks",
        none.clone(),
        200,
        hooks,
    );
    endpoint!(
        "post",
        "/admin/sites/{site}/webhooks",
        "createWebhook",
        crate::hooks::Destination,
        201,
        object(json!({"id":id(),"secret":string()}))
    );
    endpoint!(
        "put",
        "/admin/sites/{site}/webhooks/{id}",
        "updateWebhook",
        crate::hooks::Destination,
        204,
        none.clone()
    );
    api.route(
        "delete",
        "/admin/sites/{site}/webhooks/{id}",
        "removeWebhook",
        none.clone(),
        204,
        none.clone(),
    );
    api.route(
        "get",
        "/admin/sites/{site}/anti-spam",
        "protection",
        none.clone(),
        200,
        protection,
    );
    endpoint!(
        "put",
        "/admin/sites/{site}/anti-spam",
        "setProtection",
        crate::antispam::Protection,
        204,
        none.clone()
    );
    api.route(
        "delete",
        "/admin/sites/{site}/anti-spam",
        "disableProtection",
        none.clone(),
        204,
        none.clone(),
    );
    let smtp=api.define("SmtpOverview",json!({"type":"object","required":["enabled","configured","unreadable"],"properties":{
        "enabled":boolean(),"configured":boolean(),"unreadable":boolean(),"host":string(),"port":{"type":"integer"},"username":nullable(),"from":string(),"starttls":boolean()
    }}));
    let failure=api.define("Failure",object(json!({"id":id(),"channel":string(),"attempts":{"type":"integer"},"error":nullable(),"finishedAt":nullable()})));
    api.route(
        "get",
        "/admin/sites/{site}/smtp",
        "smtp",
        none.clone(),
        200,
        smtp,
    );
    endpoint!(
        "put",
        "/admin/sites/{site}/smtp",
        "setSmtp",
        crate::delivery::Smtp,
        204,
        none.clone()
    );
    api.route(
        "delete",
        "/admin/sites/{site}/smtp",
        "disableSmtp",
        none.clone(),
        204,
        none.clone(),
    );
    api.route(
        "get",
        "/admin/sites/{site}/failures",
        "failures",
        none.clone(),
        200,
        items(failure),
    );
    api.route(
        "post",
        "/admin/sites/{site}/failures/{id}/retry",
        "retry",
        none.clone(),
        204,
        none.clone(),
    );
    endpoint!(
        "patch",
        "/admin/sites/{site}/comments/{id}",
        "moderate",
        Modification,
        204,
        none.clone()
    );
    api.route(
        "delete",
        "/admin/sites/{site}/comments/{id}",
        "deleteComment",
        none.clone(),
        204,
        none.clone(),
    );
    api.route(
        "get",
        "/admin/sites/{site}/rules",
        "rules",
        none.clone(),
        200,
        items(rule.clone()),
    );
    endpoint!(
        "post",
        "/admin/sites/{site}/rules",
        "addRule",
        NewRule,
        201,
        rule
    );
    api.route(
        "delete",
        "/admin/sites/{site}/rules/{id}",
        "removeRule",
        none.clone(),
        204,
        none,
    );
    api.finish()
}
