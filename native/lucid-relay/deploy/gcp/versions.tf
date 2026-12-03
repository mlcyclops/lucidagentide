terraform {
  required_version = ">= 1.6.0"

  required_providers {
    google = {
      source  = "hashicorp/google"
      version = ">= 6.0.0, < 7.0.0"
    }
  }
}

provider "google" {
  project = var.project
  region  = var.gcp_region

  default_labels = {
    "lucid-meet"   = "capacity"
    "lucid-region" = var.region
  }
}
