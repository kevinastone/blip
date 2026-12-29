pub mod m0001_init;
pub mod m0002_sort_and_window_retention;

use sea_orm_migration::prelude::*;

pub struct Migrator;

#[async_trait::async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![
            Box::new(m0001_init::Migration),
            Box::new(m0002_sort_and_window_retention::Migration),
        ]
    }
}
