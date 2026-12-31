//! Devices supply non-secret window state and acknowledge applied actions.
use super::*;
use axum::http::StatusCode;

pub(crate) async fn sync(
    State(state): State<WorkbenchState>,
    Json(mut body): Json<Value>,
) -> Result<Json<Value>, StatusCode> {
    let id = body["device"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or(StatusCode::BAD_REQUEST)?
        .to_owned();
    let window = body["window"]
        .as_str()
        .ok_or(StatusCode::BAD_REQUEST)?
        .to_owned();
    let key = format!("device.{id}");
    body.as_object_mut()
        .ok_or(StatusCode::BAD_REQUEST)?
        .remove("drafts");
    let mut pending = vec![];
    update(&state, &key, |v| {
        v["id"] = json!(id);
        v["windows"][&window] = body.clone();
        v["online"] = body["online"].clone();
        if v["activeWindow"].is_null() || body["active"] == true {
            v["activeWindow"] = json!(window);
        }
        v["preferences"] = body["preferences"].clone();
        for a in v["actions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|a| a["kind"] == "preference" && a["status"].is_null())
            .cloned()
            .collect::<Vec<_>>()
        {
            if let Some(name) = a["target"].as_str() {
                v["preferences"][name] = a["value"].clone();
            }
        }
        v["notifications"] = body["notifications"].clone();
        v["lastSync"] = json!(chrono::Utc::now());
        if body["online"] == true {
            for a in v["actions"]
                .as_array_mut()
                .into_iter()
                .flatten()
                .filter(|a| a["window"] == window)
            {
                if a["state"] == "queued" || a["state"] == "pending" {
                    a["state"] = json!("pending");
                    pending.push(a.clone())
                }
            }
        }
    })
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    update(&state, "device-index", |v| v[&id] = json!(true))
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(json!({"pending":pending})))
}
pub(crate) async fn ack(
    State(state): State<WorkbenchState>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, StatusCode> {
    let id = body["device"].as_str().ok_or(StatusCode::BAD_REQUEST)?;
    if !matches!(body["status"].as_str(), Some("applied" | "failed")) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let mut found = false;
    update(&state, &format!("device.{id}"), |v| {
        for a in v["actions"].as_array_mut().into_iter().flatten() {
            if a["id"] == body["id"] && a["window"] == body["window"] && a["state"] == "pending" {
                a["state"] = body["status"].clone();
                a["status"] = body["status"].clone();
                a["reason"] = body["reason"].clone();
                found = true;
            }
        }
    })
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    if !found {
        return Err(StatusCode::NOT_FOUND);
    }
    Ok(Json(json!({"ok":true})))
}
pub(super) async fn run(state: &WorkbenchState, r: &Request, c: &Session) -> Answer {
    if r.path == "device list" {
        return Ok(json!(read(state, "device-index")
            .as_object()
            .into_iter()
            .flat_map(|m| m.keys())
            .map(|k| read(state, &format!("device.{k}")))
            .collect::<Vec<_>>()));
    }
    let id = r.required(0)?;
    let key = format!("device.{id}");
    let v = read(state, &key);
    if r.path == "device drafts" {
        return Err(err("permission_denied", "Drafts are private to the device"));
    }
    if v.is_null() {
        return Err(err("unknown_device", id));
    }
    let windows = v["windows"]
        .as_object()
        .ok_or_else(|| err("unknown_window", id))?;
    let win = r
        .flag("--window")
        .or(v["activeWindow"].as_str())
        .or_else(|| windows.keys().next().map(String::as_str))
        .ok_or_else(|| err("unknown_window", id))?;
    let w = windows.get(win).ok_or_else(|| err("unknown_window", win))?;
    match r.path.as_str() {
        "device windows" => Ok(json!(windows
            .iter()
            .map(|(k, w)| json!({"device":id,"id":k,"online":w["online"]}))
            .collect::<Vec<_>>())),
        "device notifications" => Ok(v["notifications"].clone()),
        "device preferences" => Ok(v["preferences"].clone()),
        "device controls" => Ok(w["screen"]["controls"].clone()),
        "device screen" => Ok(w["screen"].clone()),
        "device pending" | "device acknowledgements" => Ok(json!(v["actions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|a| a["status"].is_null() == (r.path == "device pending"))
            .collect::<Vec<_>>())),
        "device open" => {
            let (kind, target) = ["chat", "file", "message", "settings"]
                .into_iter()
                .find_map(|k| r.flag(&format!("--{k}")).map(|t| (k, t)))
                .ok_or_else(|| err("invalid_arguments", "Choose a target"))?;
            let request = json!({"id":uuid::Uuid::new_v4().to_string(),"device":id,"window":win,"state":"queued","kind":kind,"target":target,"projectId":c.project_id,"root":c.project_path,"chatId":r.flag("--chat-id").unwrap_or(&c.id)});
            update(state, &key, |v| {
                if !v["actions"].is_array() {
                    v["actions"] = json!([])
                }
                v["actions"].as_array_mut().unwrap().push(request.clone())
            })?;
            Ok(request)
        }
        _ => Ok(v),
    }
}

pub(super) fn preference(
    device: &mut Value,
    key: &str,
    value: &Value,
    caller: Option<&Session>,
    window: Option<&str>,
) {
    device["preferences"][key] = value.clone();
    let request = json!({"id":uuid::Uuid::new_v4().to_string(),"device":device["id"],"window":window.or(device["activeWindow"].as_str()),"state":"queued",
        "kind":"preference","target":key,"value":value,"projectId":caller.map(|s|&s.project_id),"root":caller.map(|s|&s.project_path),"chatId":caller.map(|s|&s.id)});
    if !device["actions"].is_array() {
        device["actions"] = json!([])
    }
    let list = device["actions"].as_array_mut().unwrap();
    list.retain(|a| {
        !(a["state"] == "queued"
            && a["kind"] == "preference"
            && a["target"] == key
            && a["window"] == request["window"])
    });
    list.push(request);
}
