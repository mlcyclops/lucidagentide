# Google Cloud capacity for one Meeting Hub region (SC-1f)

Contract SC-1 revision 6, SC-1f (sections 2.3, 2.4, 3.3, 3.4; P2, P4, P24, P26). This Terraform builds one region's
media and TURN pools on Google Cloud so that the relay's capacity controller can grow and shrink them by itself, and
new instances join the relay without a join code (`meet-linux.sh --attest gcp`). It mirrors `deploy/azure/` (read its
README for what is the same: ports, node names, the drain and remove path) and `docs/capacity-controller-sc1d.md`.

Nothing in this folder has been applied by its authors. Apply it in a test project first.

## 1. What each file creates

| File | Creates |
| --- | --- |
| `versions.tf` | Terraform 1.6 or later, the `google` provider (6.x), default labels `lucid-meet` and `lucid-region`. |
| `main.tf` | With `create_shared`, the APIs (Compute Engine, Memorystore, IAM, IAM credentials, STS, Secret Manager, Cloud DNS). The VPC `<prefix>-vpc`, the subnet `<prefix>-nodes` with Private Google Access, a Cloud Router with Cloud NAT, the firewall rules `media` and `turn`, and the two pools. |
| `modules/pool` | Used twice (media, TURN): `max_capacity` reserved external addresses labeled `lucid-pool=<prefix>-<role>` (with `dns_managed_zone`, their A records), the instance template (Ubuntu 24.04, Shielded VM, OS Login, no external address of its own, the node service account, cloud-init) and the regional managed instance group `<prefix>-<role>` (opportunistic updates, no redistribution between zones; Terraform never resets its size after the first apply). |
| `identity.tf` | With `create_shared`: the workload identity pool and OIDC provider of the relay's issuer, the capacity and node service accounts and three custom roles. Always: this region's conditional bindings and the node's access to its certificate secret. |
| `redis.tf` | Memorystore for Redis `<prefix>-redis`: Standard tier (a replica in another zone, automatic failover), Redis 7.2, AUTH, TLS (server authentication, port 6378), reachable from the VPC only. |
| `outputs.tf` | Section 6. |
| `node-bootstrap.sh` | Not a resource: the instance bootstrap cloud-init writes to `/usr/local/sbin/lucid-node-bootstrap` and runs once (section 3). |

### Firewall

| Rule (target tag) | Ingress allowed | Refused |
| --- | --- | --- |
| `<prefix>-media` | TCP 7443 (LiveKit behind Caddy), TCP 7881, UDP 50000 to 60000, from `client_cidrs` | everything else (VPC default), LiveKit metrics (6789) included |
| `<prefix>-turn` | UDP and TCP 3478, TCP 5349, UDP 49160 to 49260, from `client_cidrs` | everything else |

No SSH rule exists. Reach an instance through IAP TCP forwarding with OS Login (add a rule for
`35.235.240.0/20` on port 22 yourself if you want it).

## 2. Before you apply

1. **The installer.** Publish the `meet-linux.sh` of your relay release at an HTTPS URL and take its SHA-256.
2. **The node names and their certificate.** Each node serves as `ip-<a>-<b>-<c>-<d>.<node_domain>`, named after its
   public address, and every address a pool can ever use is one of its reserved addresses, made here. Put a publicly
   trusted wildcard certificate for `*.<node_domain>` with its key in a Secret Manager secret of the project as one PEM
   text (leaf, issuing CAs, then the private key), one secret per region, and pass its id as `tls_secret_id`. With
   `dns_managed_zone` Terraform makes the A records; otherwise make them from the `media_addresses` and
   `turn_addresses` outputs.
3. **The organization CA** (PEM), the same `ca.crt` a code join uses.
4. **The relay's OIDC issuer** (section 7): its URL and the subject of the token the relay presents.
5. **Who applies**: Owner of the project, or the roles to enable services, create networks, instances, Memorystore,
   service accounts, custom roles and IAM bindings with conditions, and `iam.serviceAccounts.actAs` on the node service
   account.
6. **Quotas**: vCPUs of the machine family and static external IPv4 addresses (`media_max_capacity +
   turn_max_capacity`) in the region.

## 3. What an instance does at its first boot

cloud-init installs `jq`, `curl` and `openssl`, writes `/etc/lucid-bootstrap/env.json` (role, region, pool, relay URL,
script URL and SHA-256, node domain, secret id, the Memorystore server CA; no secret), `/etc/lucid-bootstrap/ca.crt`
and the bootstrap, then runs it, logging to `/var/log/lucid-node-bootstrap.log`:

1. Reads its project, zone, name and private address from the metadata server.
2. Takes a free reserved address of its pool (`addresses.list` by the `lucid-pool` label and status `RESERVED`, then
   `instances.addAccessConfig` with it; an address another instance took is refused and the next one tried). The
   address returns to the pool when the instance is deleted. Until then the instance reaches the internet through
   Cloud NAT.
3. Fetches the certificate from Secret Manager and checks it covers its name and is valid for a day more. A media node
   adds the Memorystore server CA to the system trust store (LiveKit checks Redis's certificate against it).
4. Downloads `meet_linux_script_url`, checks the SHA-256, then runs:

```
meet-linux.sh --role media|turn --region <region> --attest gcp --relay <relay_nodes_url> \
  --ca /etc/lucid-bootstrap/ca.crt --host ip-<a>-<b>-<c>-<d>.<node_domain> \
  --external-ip <public>/<private> --tls-cert <leaf and chain> --tls-key <key>
```

Every Google call uses the service account token of the metadata server; there is no key file. Retries cover the
minutes right after an apply when the bindings are not yet in force.

### The attested join (2.3, P2)

`--attest gcp` asks the metadata server for the instance's identity token with the audience
`<relay_nodes_url>/v1/nodes/join?nonce=<nonce>` and `format=full`: a JWT signed by Google (RS256) carrying the
project, zone, instance id and name under `google.compute_engine`, which only that instance's metadata server issues.
The relay checks the signature against Google's keys (`https://www.googleapis.com/oauth2/v3/certs`, read again hourly
or for a new key id), the issuer `https://accounts.google.com`, the audience (its own `nodes_public` and the nonce, so
`relay_nodes_url` must equal relay.json `nodes_public` exactly), the token's time, then the policy's project and region
(the zone), then reads the instance through Compute Engine (`instances.get`: the same id, `RUNNING`) and the policy's
group for the role (`listManagedInstances`: a member). The nonce is single use, five minutes, and bound to the key of
the node's certificate request. Each instance id joins once; the certificate server's ledger sees
`gcp-instance:<instance id>`.

## 4. Applying

```
terraform init
terraform apply \
  -var region=us-central -var project=acme-meet-prod -var gcp_region=us-east1 \
  -var relay_nodes_url=https://relay.example.org:8445 -var "org_ca_pem=$(cat ca.crt)" \
  -var meet_linux_script_url=https://downloads.example.org/lucid/meet-linux.sh -var meet_linux_script_sha256=<sha256> \
  -var node_domain=nodes.us-central.example.org -var tls_secret_id=lucid-nodes-us-central -var dns_managed_zone=<zone> \
  -var federation_issuer_url=<issuer URL> -var federation_subject=<subject> \
  -var media_capacity=2 -var media_max_capacity=12 -var turn_capacity=1 -var turn_max_capacity=4
```

A second region in the same project: `-var create_shared=false`. Keep the state in an encrypted remote backend: it
holds the Memorystore AUTH string.

## 5. Parameters

| Parameter | Meaning | Default |
| --- | --- | --- |
| `region` | Lucid region name: relay.json `region`, the `media_pools` key, the policy region. | required |
| `project` | Google Cloud project; the policy's `provider.project`. | required |
| `gcp_region` | Google Cloud region; the policy's `provider.region`. | required |
| `name_prefix` | Prefix of the resource names (at most 20 characters). | `lucid-<region>` |
| `create_shared` | Create the APIs, the pool and provider, both service accounts and the custom roles (first region of a project). | `true` |
| `wif_pool_id`, `wif_provider_id` | The workload identity pool and provider. | `lucid-relay`, `relay-issuer` |
| `capacity_service_account` | Account id the relay impersonates. | `lucid-meet-capacity` |
| `node_service_account` | Account id of the nodes. | `lucid-meet-node` |
| `relay_nodes_url` | The relay's nodes port, exactly relay.json `nodes_public`. | required |
| `org_ca_pem` | The organization CA certificate (PEM). Public. | required |
| `meet_linux_script_url` | HTTPS URL of the pinned `meet-linux.sh`. | required |
| `meet_linux_script_sha256` | Its SHA-256 (hex). | required |
| `node_domain` | DNS domain of the node names. | required |
| `tls_secret_id` | Secret Manager secret with the wildcard certificate and key (one PEM text). | required |
| `dns_managed_zone` | Cloud DNS zone of `node_domain` for the pool A records; empty: make them yourself. | `""` |
| `subnet_cidr` | The nodes' subnet. | `10.60.0.0/20` |
| `client_cidrs` | Sources allowed to the media and TURN ports. | `["0.0.0.0/0"]` |
| `image` | Node boot image. | `ubuntu-os-cloud/ubuntu-2404-lts-amd64` |
| `media_machine_type` | Media node machine type (size C of the operator guide). | `n2-standard-8` |
| `media_capacity` | Media instances at the first apply: the policy's `media.min`. | `2` |
| `media_max_capacity` | The policy's `media.max`: the media pool's reserved addresses (1 to 16). | `12` |
| `turn_machine_type` | TURN node machine type. | `n2-standard-4` |
| `turn_capacity` | TURN instances at the first apply: the policy's `turn.min`. | `1` |
| `turn_max_capacity` | The policy's `turn.max`: the TURN pool's reserved addresses (1 to 16). | `4` |
| `redis_memory_size_gb` | Memorystore size. | `5` |
| `federation_issuer_url` | Issuer URL (`iss`) of the relay's token. | required |
| `federation_subject` | Its subject (`sub`); the provider's attribute condition admits only it. | required |
| `federation_audiences` | Audiences the provider takes; empty: its own resource name (the `audience` output). | `[]` |

Keep the policy's `media.max` and `turn.max` at or below the pools' maximums: a group can grow past its pool, but the
extra instances find no address and never join.

## 6. Outputs and where each goes

| Output | Goes to |
| --- | --- |
| `audience` | relay.json `gcp.audience` (and the audience of the token the issuer writes, unless `federation_audiences` says otherwise) |
| `capacity_service_account` | relay.json `gcp.service_account` |
| `policy_provider` | the capacity policy's `regions.<region>.provider` |
| `redis_address` | relay.json `media_pools.<region>.address`, with `"tls": true` |
| `redis_name` | the relay's `password_file` (below) |
| `media_addresses`, `turn_addresses` | the DNS A records (made already with `dns_managed_zone`) |

On the relay host:

```
gcloud redis instances get-auth-string <redis_name> --region <gcp_region> --format 'value(authString)' \
  >/etc/lucid-meet/redis-us-central.pw
chmod 600 /etc/lucid-meet/redis-us-central.pw
```

The relay itself does not talk to Redis; its media nodes do, and they trust the Memorystore server CA from their
bootstrap.

relay.json:

```json
"nodes_port": 8445,
"nodes_public": "https://relay.example.org:8445",
"media_pools": {
  "us-central": {"address": "<redis_address>", "tls": true, "password_file": "/etc/lucid-meet/redis-us-central.pw"}
},
"gcp": {"audience": "<audience>", "service_account": "<capacity_service_account>", "token_file": "/run/lucid-meet/gcp-token"}
```

The policy region (signed by the organization root):

```json
"us-central": {"relay": {"min": 0, "max": 1}, "media": {"min": 2, "max": 12}, "turn": {"min": 1, "max": 4}, "mode": "auto",
               "provider": {"kind": "gcp", "project": "acme-meet-prod", "region": "us-east1",
                            "instance_groups": {"media": "projects/acme-meet-prod/regions/us-east1/instanceGroupManagers/lucid-us-central-media",
                                                "turn": "projects/acme-meet-prod/regions/us-east1/instanceGroupManagers/lucid-us-central-turn"}}}
```

## 7. Permissions and why

The capacity service account (the relay: STS token exchange, then `generateAccessToken`; only
`principal://.../subject/<federation_subject>` holds `roles/iam.workloadIdentityUser` on it). Custom role
`lucidMeetCapacity`, bound with a condition naming this region's two groups and the instances of this region's zones
whose names start with `<prefix>-`:

| Permission | Why |
| --- | --- |
| `compute.instanceGroupManagers.update` | `resize` (the desired count) and `deleteInstances` (a drained node; the group's target size drops by one) |
| `compute.instanceGroupManagers.get` | `listManagedInstances`: a joining instance is a member of the policy's group |
| `compute.instances.get` | a joining instance's id and status |

The node service account. Custom role `lucidMeetNode`, bound with a condition naming this region's pool addresses, its
subnet, its group instances and their zone operations; `lucidMeetNodeList` (unconditioned: a list has no name to
condition on); and Secret Manager Secret Accessor on `tls_secret_id` only:

| Permission | Why |
| --- | --- |
| `compute.addresses.list`, `compute.addresses.get` | find a free address of the pool |
| `compute.addresses.use`, `compute.instances.addAccessConfig`, `compute.subnetworks.useExternalIp` | take it |
| `compute.instances.get`, `compute.zoneOperations.get` | follow the operation |

Its identity tokens are the attested join's proof; they need no role.

The relay gets its token as on Azure (`deploy/azure/README.md` section 8): the organization's issuer writes a
short-lived JWT for `federation_subject` (audience: the `audience` output) to `gcp.token_file`. The relay exchanges it
at `sts.googleapis.com`, impersonates the capacity service account for one hour and renews 5 minutes before it ends. A
refused token, impersonation or API call stops automatic mode in that region with a console alert until an admin
presses Resume.

## 8. Validating

```
terraform fmt -check -recursive
terraform init -backend=false
terraform validate
```

They check the files only; nothing here calls Google Cloud.
