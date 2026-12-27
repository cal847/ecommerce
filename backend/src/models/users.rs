/*
Defines the data shape of users
*/

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(sqlx::Type, Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[sqlx(type_name = "user_role", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum UserRole {
    Customer,
    Admin,
    Rider,
}

#[derive(sqlx::FromRow, Serialize, Debug, Clone)]
pub struct User {
    pub id: Uuid,
    pub phone: Option<String>,
    pub email: Option<String>,

    // Skip password hash
    #[serde(skip_serializing)]
    pub password_hash: Option<String>,

    pub full_name: Option<String>,
    pub role: UserRole,
    pub is_active: bool,
    pub email_verified_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Deserialize, Debug)]
pub struct CreateUserRequest {
    pub full_name: String,
    pub phone: String,
    pub email: Option<String>,
    pub password: String,
}

#[derive(Deserialize, Debug)]
pub struct LoginRequest {
    pub phone_or_email: String, // phone or email
    pub password: String,
}

#[derive(Deserialize, Debug)]
pub struct UpdateUserRequest {
    pub phone: Option<String>,
    pub email: Option<String>,
    pub full_name: Option<String>,
    // pub role: Option<UserRole>,
}

#[derive(Deserialize, Debug)]
pub struct ChangePasswordRequest {
    pub current_password: String,
    pub new_password: String,
}
