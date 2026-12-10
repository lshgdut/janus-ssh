//! `ProjectService` 的行为测试 —— CRUD、排序、归属、删除解绑。

use janus_ssh_lib::domain::{Behavior, Profile, Project};
use janus_ssh_lib::error::AppError;
use janus_ssh_lib::persistence::atomic_json_store::AtomicJsonStore;
use janus_ssh_lib::persistence::profile_dao::{JsonProfileDAO, ProfileDAO};
use janus_ssh_lib::persistence::project_dao::{JsonProjectDAO, ProjectDAO};
use janus_ssh_lib::services::profile_service::ProfileService;
use janus_ssh_lib::services::project_service::ProjectService;
use std::sync::Arc;
use tokio::sync::RwLock;
use uuid::Uuid;

type Profiles = Arc<RwLock<ProfileService>>;

async fn service() -> (tempfile::TempDir, Profiles, ProjectService) {
    let dir = tempfile::tempdir().unwrap();
    let store = AtomicJsonStore::new(dir.path()).await.unwrap();
    let profile_dao: Arc<dyn ProfileDAO> = Arc::new(JsonProfileDAO::new(store.clone()));
    let project_dao: Arc<dyn ProjectDAO> = Arc::new(JsonProjectDAO::new(store));
    let profiles = profile_dao.load_all().await.unwrap();
    let profile_service: Profiles =
        Arc::new(RwLock::new(ProfileService::new(profile_dao, profiles)));
    let projects = project_dao.load_all().await.unwrap();
    let svc = ProjectService::new(project_dao, projects, profile_service.clone());
    (dir, profile_service, svc)
}

async fn add_profile(profiles: &Profiles, name: &str) -> Profile {
    profiles
        .write()
        .await
        .create(name.into(), "example".into(), vec![], Behavior::default(), None)
        .await
        .unwrap()
}

#[tokio::test]
async fn create_assigns_increasing_order() {
    let (_dir, _profiles, mut svc) = service().await;
    let a = svc.create("a".into(), "blue".into(), None).await.unwrap();
    let b = svc.create("b".into(), "green".into(), None).await.unwrap();
    assert_eq!(a.order, 0);
    assert_eq!(b.order, 1);
    // list 按 order 升序
    let all = svc.list().await;
    assert_eq!(all.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["a", "b"]);
}

#[tokio::test]
async fn duplicate_name_is_rejected() {
    let (_dir, _profiles, mut svc) = service().await;
    svc.create("a".into(), "blue".into(), None).await.unwrap();
    let err = svc.create("a".into(), "rose".into(), None).await.unwrap_err();
    assert!(matches!(err, AppError::DuplicateProjectName { .. }), "got: {err:?}");
}

#[tokio::test]
async fn empty_name_and_unknown_color_are_rejected() {
    let (_dir, _profiles, mut svc) = service().await;
    assert!(matches!(
        svc.create("  ".into(), "blue".into(), None).await.unwrap_err(),
        AppError::Validation { .. }
    ));
    assert!(matches!(
        svc.create("a".into(), "chartreuse".into(), None).await.unwrap_err(),
        AppError::Validation { .. }
    ));
}

#[tokio::test]
async fn update_keeps_the_order_and_the_creation_time() {
    let (_dir, _profiles, mut svc) = service().await;
    let a = svc.create("a".into(), "blue".into(), None).await.unwrap();
    let b = svc.create("b".into(), "green".into(), None).await.unwrap();

    let mut edited = a.clone();
    edited.name = "a2".into();
    edited.color = "rose".into();
    edited.order = 99; // 编辑抽屉不该打乱排序
    svc.update(edited).await.unwrap();

    let stored = svc.get(&a.id).await.unwrap();
    assert_eq!(stored.name, "a2");
    assert_eq!(stored.color, "rose");
    assert_eq!(stored.order, 0);
    assert_eq!(stored.created_at, a.created_at);
    // b 没被动过
    assert_eq!(svc.get(&b.id).await.unwrap().order, 1);
}

#[tokio::test]
async fn reorder_normalizes_to_zero_based() {
    let (_dir, _profiles, mut svc) = service().await;
    let a = svc.create("a".into(), "blue".into(), None).await.unwrap();
    let b = svc.create("b".into(), "green".into(), None).await.unwrap();
    let c = svc.create("c".into(), "amber".into(), None).await.unwrap();

    svc.reorder(vec![c.id, a.id, b.id]).await.unwrap();

    let all = svc.list().await;
    assert_eq!(all.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["c", "a", "b"]);
    assert_eq!(all.iter().map(|p| p.order).collect::<Vec<_>>(), [0, 1, 2]);
}

#[tokio::test]
async fn reorder_rejects_an_incomplete_or_repeated_list() {
    let (_dir, _profiles, mut svc) = service().await;
    let a = svc.create("a".into(), "blue".into(), None).await.unwrap();
    let _b = svc.create("b".into(), "green".into(), None).await.unwrap();

    assert!(matches!(
        svc.reorder(vec![a.id]).await.unwrap_err(),
        AppError::Validation { .. }
    ));
    assert!(matches!(
        svc.reorder(vec![a.id, a.id]).await.unwrap_err(),
        AppError::Validation { .. }
    ));
    assert!(matches!(
        svc.reorder(vec![a.id, Uuid::new_v4()]).await.unwrap_err(),
        AppError::ProjectNotFound { .. }
    ));
}

#[tokio::test]
async fn assign_moves_a_profile_and_overwrites_the_old_project() {
    let (_dir, profiles, mut svc) = service().await;
    let a = svc.create("a".into(), "blue".into(), None).await.unwrap();
    let b = svc.create("b".into(), "green".into(), None).await.unwrap();
    let p = add_profile(&profiles, "p").await;

    svc.assign_profiles(Some(a.id), vec![p.id]).await.unwrap();
    assert_eq!(profiles.read().await.get(&p.id).await.unwrap().project_id, Some(a.id));

    // 再移到 b —— 覆盖，不校验「一个 profile 只能在一个项目」。
    svc.assign_profiles(Some(b.id), vec![p.id]).await.unwrap();
    assert_eq!(profiles.read().await.get(&p.id).await.unwrap().project_id, Some(b.id));

    // 移出项目
    svc.assign_profiles(None, vec![p.id]).await.unwrap();
    assert_eq!(profiles.read().await.get(&p.id).await.unwrap().project_id, None);
}

#[tokio::test]
async fn assign_rejects_an_unknown_project_or_profile() {
    let (_dir, profiles, mut svc) = service().await;
    let p = add_profile(&profiles, "p").await;

    assert!(matches!(
        svc.assign_profiles(Some(Uuid::new_v4()), vec![p.id]).await.unwrap_err(),
        AppError::ProjectNotFound { .. }
    ));
    let a = svc.create("a".into(), "blue".into(), None).await.unwrap();
    assert!(matches!(
        svc.assign_profiles(Some(a.id), vec![Uuid::new_v4()]).await.unwrap_err(),
        AppError::ProfileNotFound { .. }
    ));
}

#[tokio::test]
async fn delete_unbinds_the_members_and_keeps_the_profiles() {
    let (_dir, profiles, mut svc) = service().await;
    let a = svc.create("a".into(), "blue".into(), None).await.unwrap();
    let p = add_profile(&profiles, "p").await;
    let other = add_profile(&profiles, "other").await;
    svc.assign_profiles(Some(a.id), vec![p.id]).await.unwrap();

    svc.delete(&a.id).await.unwrap();

    assert!(svc.get(&a.id).await.is_none());
    let all = profiles.read().await.list().await;
    assert_eq!(all.len(), 2, "删项目不删 profile");
    assert_eq!(all.iter().find(|x| x.id == p.id).unwrap().project_id, None);
    assert_eq!(all.iter().find(|x| x.id == other.id).unwrap().project_id, None);
}

#[tokio::test]
async fn delete_of_an_unknown_project_is_rejected() {
    let (_dir, _profiles, mut svc) = service().await;
    assert!(matches!(
        svc.delete(&Uuid::new_v4()).await.unwrap_err(),
        AppError::ProjectNotFound { .. }
    ));
}

/// A profile DAO whose writes always fail — the "解绑失败" path.
struct FailingProfileDAO {
    inner: Arc<dyn ProfileDAO>,
}

#[async_trait::async_trait]
impl ProfileDAO for FailingProfileDAO {
    async fn load_all(&self) -> Result<Vec<Profile>, AppError> {
        self.inner.load_all().await
    }
    async fn upsert(&self, _profile: &Profile) -> Result<(), AppError> {
        Err(AppError::Io {
            path: "profiles.json".into(),
            reason: "disk full".into(),
        })
    }
    async fn delete(&self, id: &Uuid) -> Result<(), AppError> {
        self.inner.delete(id).await
    }
    async fn exists_name(&self, name: &str, excluding: Option<&Uuid>) -> Result<bool, AppError> {
        self.inner.exists_name(name, excluding).await
    }
}

#[tokio::test]
async fn a_delete_whose_unbind_fails_keeps_the_project() {
    let dir = tempfile::tempdir().unwrap();
    let store = AtomicJsonStore::new(dir.path()).await.unwrap();
    let inner: Arc<dyn ProfileDAO> = Arc::new(JsonProfileDAO::new(store.clone()));
    let project_dao: Arc<dyn ProjectDAO> = Arc::new(JsonProjectDAO::new(store));

    // 一个已经属于项目 a 的 profile —— 直接写进 DAO，因为等会儿要用的
    // ProfileService 写不进去（它的 DAO 只会失败）。
    let a_id = Uuid::new_v4();
    let now = chrono::Utc::now();
    let member = Profile {
        id: Uuid::new_v4(),
        name: "p".into(),
        ssh_host_alias: "example".into(),
        forwards: vec![],
        behavior: Behavior::default(),
        project_id: Some(a_id),
        created_at: now,
        updated_at: now,
    };
    inner.upsert(&member).await.unwrap();

    let project = Project {
        id: a_id,
        name: "a".into(),
        color: "blue".into(),
        description: None,
        order: 0,
        created_at: now,
        updated_at: now,
    };
    project_dao.upsert(&project).await.unwrap();

    // 一个只能读、不能写的 profile DAO。
    let failing: Arc<dyn ProfileDAO> = Arc::new(FailingProfileDAO { inner: inner.clone() });
    let profiles: Profiles = Arc::new(RwLock::new(ProfileService::new(
        failing,
        inner.load_all().await.unwrap(),
    )));
    let mut svc = ProjectService::new(project_dao, vec![project], profiles);

    let err = svc.delete(&a_id).await.unwrap_err();
    assert!(matches!(err, AppError::Io { .. }), "got: {err:?}");
    // 项目还在 —— 不留「项目没了但 profile 还指着它」的半状态。
    assert!(svc.get(&a_id).await.is_some());
}
