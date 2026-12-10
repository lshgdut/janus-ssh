//! `ProjectService` 的行为测试 —— CRUD、排序、归属、删除解绑。

use janus_ssh_lib::domain::{Behavior, Profile, Project};
use janus_ssh_lib::error::AppError;
use janus_ssh_lib::persistence::atomic_json_store::AtomicJsonStore;
use janus_ssh_lib::persistence::profile_dao::{JsonProfileDAO, ProfileDAO};
use janus_ssh_lib::persistence::project_dao::{JsonProjectDAO, ProjectDAO};
use janus_ssh_lib::services::profile_service::ProfileService;
use janus_ssh_lib::services::project_service::ProjectService;
use std::sync::atomic::{AtomicUsize, Ordering};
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

/// 一个**全新的** ProjectDAO —— 同一个目录，重新打开 store。
///
/// 用它读回来的才是落盘的结果，而不是服务里的内存缓存 —— 落盘路径就得这么测。
async fn fresh_project_dao(dir: &tempfile::TempDir) -> JsonProjectDAO {
    let store = AtomicJsonStore::new(dir.path()).await.unwrap();
    JsonProjectDAO::new(store)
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
    // 长度对、但有一个 id 根本不是项目 —— spec §2.1：「必须恰好覆盖当前全部
    // 项目（多一个、少一个都报 Validation）」。多出来的那个就是「多一个」。
    let ghost = Uuid::new_v4();
    let err = svc.reorder(vec![a.id, ghost]).await.unwrap_err();
    assert!(matches!(err, AppError::Validation { .. }), "got: {err:?}");
    assert!(
        err.to_string().contains(&ghost.to_string()),
        "the message names the unknown id: {err}"
    );
}

#[tokio::test]
async fn assign_moves_a_profile_and_overwrites_the_old_project() {
    let (_dir, profiles, mut svc) = service().await;
    let a = svc.create("a".into(), "blue".into(), None).await.unwrap();
    let b = svc.create("b".into(), "green".into(), None).await.unwrap();
    let p = add_profile(&profiles, "p").await;

    assert_eq!(svc.assign_profiles(Some(a.id), vec![p.id]).await.unwrap(), 1);
    assert_eq!(profiles.read().await.get(&p.id).await.unwrap().project_id, Some(a.id));

    // 再移到 b —— 覆盖，不校验「一个 profile 只能在一个项目」。
    assert_eq!(svc.assign_profiles(Some(b.id), vec![p.id]).await.unwrap(), 1);
    assert_eq!(profiles.read().await.get(&p.id).await.unwrap().project_id, Some(b.id));

    // 移出项目
    assert_eq!(svc.assign_profiles(None, vec![p.id]).await.unwrap(), 1);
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

#[tokio::test]
async fn update_of_an_unknown_project_is_rejected() {
    let (_dir, _profiles, mut svc) = service().await;
    let now = chrono::Utc::now();
    let ghost = Project {
        id: Uuid::new_v4(),
        name: "ghost".into(),
        color: "blue".into(),
        description: None,
        order: 0,
        created_at: now,
        updated_at: now,
    };
    assert!(matches!(
        svc.update(ghost).await.unwrap_err(),
        AppError::ProjectNotFound { .. }
    ));
}

#[tokio::test]
async fn reorder_is_written_to_the_file() {
    let (dir, _profiles, mut svc) = service().await;
    let a = svc.create("a".into(), "blue".into(), None).await.unwrap();
    let b = svc.create("b".into(), "green".into(), None).await.unwrap();
    let c = svc.create("c".into(), "amber".into(), None).await.unwrap();

    svc.reorder(vec![c.id, a.id, b.id]).await.unwrap();

    // 重新打开文件读 —— 证明 reorder 真的重写了 projects.json。
    let mut stored = fresh_project_dao(&dir).await.load_all().await.unwrap();
    stored.sort_by_key(|p| p.order);
    assert_eq!(
        stored.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
        ["c", "a", "b"],
        "文件里的顺序不对"
    );
    assert_eq!(stored.iter().map(|p| p.order).collect::<Vec<_>>(), [0, 1, 2]);
}

#[tokio::test]
async fn update_is_written_to_the_file() {
    let (dir, _profiles, mut svc) = service().await;
    let a = svc.create("a".into(), "blue".into(), None).await.unwrap();

    let mut edited = a.clone();
    edited.name = "a2".into();
    edited.color = "rose".into();
    edited.description = Some("改过了".into());
    svc.update(edited).await.unwrap();

    // 重新打开文件读 —— 证明改动落盘了，不只是内存里的缓存变了。
    let stored = fresh_project_dao(&dir).await.load_all().await.unwrap();
    let stored = stored
        .iter()
        .find(|p| p.id == a.id)
        .expect("项目应该在文件里");
    assert_eq!(stored.name, "a2");
    assert_eq!(stored.color, "rose");
    assert_eq!(stored.description.as_deref(), Some("改过了"));
    assert_eq!(stored.order, a.order, "编辑不该改排序");
    assert_eq!(stored.created_at, a.created_at, "编辑不该改创建时间");
}

#[tokio::test]
async fn delete_removes_the_project_from_the_file() {
    let (dir, _profiles, mut svc) = service().await;
    let a = svc.create("a".into(), "blue".into(), None).await.unwrap();
    let b = svc.create("b".into(), "green".into(), None).await.unwrap();

    svc.delete(&a.id).await.unwrap();

    // 重新打开文件读 —— 证明项目真的从 projects.json 里没了。
    let stored = fresh_project_dao(&dir).await.load_all().await.unwrap();
    assert_eq!(stored.len(), 1, "文件里应该只剩一个项目");
    assert!(stored.iter().all(|p| p.id != a.id), "删掉的项目还在文件里");
    assert_eq!(stored[0].id, b.id, "留下的应该是另一个项目");
}

/// 数写次数的 profile DAO —— 用来证明「没必要的移动真的没写盘」。
struct CountingProfileDAO {
    inner: Arc<dyn ProfileDAO>,
    writes: Arc<AtomicUsize>,
}

#[async_trait::async_trait]
impl ProfileDAO for CountingProfileDAO {
    async fn load_all(&self) -> Result<Vec<Profile>, AppError> {
        self.inner.load_all().await
    }
    async fn upsert(&self, profile: &Profile) -> Result<(), AppError> {
        self.writes.fetch_add(1, Ordering::SeqCst);
        self.inner.upsert(profile).await
    }
    async fn delete(&self, id: &Uuid) -> Result<(), AppError> {
        self.inner.delete(id).await
    }
    async fn exists_name(&self, name: &str, excluding: Option<&Uuid>) -> Result<bool, AppError> {
        self.inner.exists_name(name, excluding).await
    }
}

#[tokio::test]
async fn assign_skips_a_profile_that_is_already_where_it_is_asked_to_be() {
    let dir = tempfile::tempdir().unwrap();
    let store = AtomicJsonStore::new(dir.path()).await.unwrap();
    let inner: Arc<dyn ProfileDAO> = Arc::new(JsonProfileDAO::new(store.clone()));
    let project_dao: Arc<dyn ProjectDAO> = Arc::new(JsonProjectDAO::new(store));

    let writes = Arc::new(AtomicUsize::new(0));
    let counting: Arc<dyn ProfileDAO> = Arc::new(CountingProfileDAO {
        inner: inner.clone(),
        writes: writes.clone(),
    });
    let profiles: Profiles = Arc::new(RwLock::new(ProfileService::new(
        counting,
        inner.load_all().await.unwrap(),
    )));
    let mut svc = ProjectService::new(project_dao, vec![], profiles.clone());

    let a = svc.create("a".into(), "blue".into(), None).await.unwrap();
    let p = add_profile(&profiles, "p").await;
    let baseline = writes.load(Ordering::SeqCst);

    // 真移动 —— 要写一次盘。
    assert_eq!(svc.assign_profiles(Some(a.id), vec![p.id]).await.unwrap(), 1);
    assert_eq!(writes.load(Ordering::SeqCst), baseline + 1, "移动该写一次");
    let after_move = profiles.read().await.get(&p.id).await.unwrap();
    assert_eq!(after_move.project_id, Some(a.id));

    // 已经在项目里了 —— 再移一次是空操作，不该重写 updated_at，也就不该写盘。
    // 计数也必须是 0：调用方报的是「真的移动了几个」，不是「用户点名了几个」。
    assert_eq!(
        svc.assign_profiles(Some(a.id), vec![p.id]).await.unwrap(),
        0,
        "空操作移动了 0 个"
    );
    assert_eq!(writes.load(Ordering::SeqCst), baseline + 1, "空操作不该写盘");
    let after_noop = profiles.read().await.get(&p.id).await.unwrap();
    assert_eq!(
        after_noop.updated_at, after_move.updated_at,
        "空操作不该改 updated_at"
    );
}

/// 一批里只有真的移动了的才计数 —— 「点名 3 个，移动 0 个」必须报 0。
#[tokio::test]
async fn assign_counts_only_the_profiles_that_moved() {
    let (_dir, profiles, mut svc) = service().await;
    let a = svc.create("a".into(), "blue".into(), None).await.unwrap();
    let already = add_profile(&profiles, "already").await;
    let moving = add_profile(&profiles, "moving").await;
    let other = add_profile(&profiles, "other").await;
    svc.assign_profiles(Some(a.id), vec![already.id]).await.unwrap();

    // already 已经在 a 里 —— 另外两个才是真的动了。
    let moved = svc
        .assign_profiles(Some(a.id), vec![already.id, moving.id, other.id])
        .await
        .unwrap();
    assert_eq!(moved, 2);
    assert_eq!(profiles.read().await.get(&moving.id).await.unwrap().project_id, Some(a.id));

    // 全部都已经在目标位置 —— 0。
    let moved = svc
        .assign_profiles(Some(a.id), vec![already.id, moving.id, other.id])
        .await
        .unwrap();
    assert_eq!(moved, 0);

    // 移出项目：三个都要动。
    let moved = svc
        .assign_profiles(None, vec![already.id, moving.id, other.id])
        .await
        .unwrap();
    assert_eq!(moved, 3);

    // 一个陌生的项目仍然是 ProjectNotFound。
    assert!(matches!(
        svc.assign_profiles(Some(Uuid::new_v4()), vec![moving.id])
            .await
            .unwrap_err(),
        AppError::ProjectNotFound { .. }
    ));
}
