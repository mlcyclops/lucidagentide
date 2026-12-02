# AWS capacity for one Meeting Hub region (SC-1f)

Contract SC-1 revision 6, SC-1f (sections 2.3, 2.4, 3.3, 3.4; P2, P4, P24, P26). This Terraform builds one region's
media and TURN pools on AWS so that the relay's capacity controller can grow and shrink them by itself, and new
instances join the relay without a join code (`meet-linux.sh --attest aws`). It mirrors `deploy/azure/` (read its
README for what is the same: ports, node names, the drain and remove path) and `docs/capacity-controller-sc1d.md`.

Nothing in this folder has been applied by its authors. Apply it in a test account first.

## 1. What each file creates

| File | Creates |
| --- | --- |
| `versions.tf` | Terraform 1.6 or later, the `aws` (5.x) and `random` providers, default tags `lucid-meet` and `lucid-region`. |
| `main.tf` | The VPC `<prefix>-vpc` with two public node subnets and two private Redis subnets in two zones, the internet gateway, the security groups `media`, `turn` and `redis`, and the two pools. |
| `modules/pool` | Used twice (media, TURN): `max_capacity` Elastic IPs tagged `lucid-pool=<prefix>-<role>` (with `route53_zone_id`, their A records), the launch template (Ubuntu 24.04, IMDSv2 only with one hop, the node instance profile, encrypted gp3 root, cloud-init) and the Auto Scaling group `<prefix>-<role>` (minimum 0, maximum `max_capacity`; Terraform never resets its desired count after the first apply). |
| `identity.tf` | With `create_shared`: the IAM OIDC provider of the relay's issuer, the capacity role (trusts that issuer and subject only) and the node role (trusts `ec2.amazonaws.com` only). Always: this region's inline policies on both roles and the instance profile `<prefix>-node`. |
| `redis.tf` | ElastiCache for Redis `<prefix>-redis`: two nodes in two zones, automatic failover, TLS required, encryption at rest, an AUTH token kept in Secrets Manager `<prefix>/redis-auth`. |
| `outputs.tf` | Section 6. |
| `node-bootstrap.sh` | Not a resource: the instance bootstrap cloud-init writes to `/usr/local/sbin/lucid-node-bootstrap` and runs once (section 3). |

### Security groups

| Group | Inbound allowed | Refused |
| --- | --- | --- |
| `media` | TCP 7443 (LiveKit behind Caddy), TCP 7881, UDP 50000 to 60000, from `client_cidrs` | everything else, LiveKit metrics (6789) included |
| `turn` | UDP and TCP 3478, TCP 5349, UDP 49160 to 49260, from `client_cidrs` | everything else |
| `redis` | TCP 6379 (TLS) from the `media` group only | everything else |

No SSH rule exists. Reach an instance through Systems Manager Session Manager (attach `AmazonSSMManagedInstanceCore`
to the node role yourself if you want it) or add a rule for your management range.

## 2. Before you apply

1. **The installer.** Publish the `meet-linux.sh` of your relay release at an HTTPS URL and take its SHA-256.
2. **The node names and their certificate.** As on Azure, each node serves as `ip-<a>-<b>-<c>-<d>.<node_domain>`,
   named after its public address, and every address a pool can ever use is one of its Elastic IPs, made here. Put a
   publicly trusted wildcard certificate for `*.<node_domain>` with its key in a Secrets Manager secret as one PEM text
   (leaf, issuing CAs, then the private key) and pass its ARN as `tls_secret_arn`. With `route53_zone_id` Terraform
   makes the A records; otherwise make them from the `media_addresses` and `turn_addresses` outputs.
3. **The organization CA** (PEM), the same `ca.crt` a code join uses.
4. **The relay's OIDC issuer** (section 7): its URL, the subject of the token the relay presents and its audience.
5. **AWS's public certificate for the instance identity signature** (section 8) for relay.json `aws.attest_ca`.
6. **Who applies**: rights to create VPC, EC2, Auto Scaling, ElastiCache, Secrets Manager and Route 53 records, IAM
   roles, policies, instance profiles and OIDC providers, and `iam:PassRole` on the node role.
7. **Quotas**: vCPUs of the instance family and Elastic IPs (the default quota is 5 per region; the pools need
   `media_max_capacity + turn_max_capacity`).

## 3. What an instance does at its first boot

cloud-init installs `jq`, `curl` and `openssl`, writes `/etc/lucid-bootstrap/env.json` (role, region, pool, relay URL,
script URL and SHA-256, node domain, secret ARN; no secret), `/etc/lucid-bootstrap/ca.crt` and the bootstrap, then runs
it, logging to `/var/log/lucid-node-bootstrap.log`:

1. Reads its instance id, AWS region and private address from IMDSv2 and its instance profile's temporary credentials.
2. Takes a free Elastic IP of its pool (`DescribeAddresses` by the `lucid-pool` tag, then `AssociateAddress` with
   `AllowReassociation=false`, so two instances never share one). The address returns to the pool when the instance
   ends.
3. Fetches the certificate from Secrets Manager and checks it covers its name and is valid for a day more.
4. Downloads `meet_linux_script_url`, checks the SHA-256, then runs:

```
meet-linux.sh --role media|turn --region <region> --attest aws --relay <relay_nodes_url> \
  --ca /etc/lucid-bootstrap/ca.crt --host ip-<a>-<b>-<c>-<d>.<node_domain> \
  --external-ip <public>/<private> --tls-cert <leaf and chain> --tls-key <key>
```

The bootstrap signs its AWS calls itself (Signature Version 4 with `openssl`); there is no AWS CLI and no stored key.
Retries cover the minutes right after an apply when the role policies are not yet in force.

### The attested join (2.3, P2)

An EC2 instance identity document carries no nonce, so `--attest aws` sends two proofs, and the relay checks both:

1. **The document and its signature**: IMDSv2's `dynamic/instance-identity/document` (its exact bytes) and
   `dynamic/instance-identity/rsa2048` (a PKCS #7 signed by AWS with RSA-2048). The relay verifies the signature with
   the region's public certificate in `aws.attest_ca` and reads the account, the AWS region, the instance id and
   `pendingTime` (never in the future).
2. **The nonce, bound by AWS**: the node signs an STS `GetCallerIdentity` request with its instance profile's
   credentials, with the relay's nonce in the signed header `x-lucid-join-nonce`, and sends the signature, never the
   credentials. The relay checks the request's shape (signed headers exactly `content-type;host;x-amz-date;
   x-amz-security-token;x-lucid-join-nonce`, STS in the document's region, dated within 15 minutes) and sends it to
   STS itself with its own copy of the nonce. STS answers only when the signature covers that nonce, with the caller
   `arn:aws:sts::<account>:assumed-role/<node role>/<instance id>`: EC2 names an instance profile session after its
   instance, and the node role trusts only `ec2.amazonaws.com`, so only a process on that instance can make the proof.
   The relay requires exactly that ARN with relay.json `aws.node_role` and the document's account and instance id.

The nonce itself is single use, five minutes, and bound to the key of the node's certificate request. Then the relay
calls `DescribeInstances` with its own role: the instance is in the policy's account and region, `running`, and its
`aws:autoscaling:groupName` tag (which only Auto Scaling sets) is the policy's group for the role. Each instance joins
once; the certificate server's ledger sees `aws-instance:<account>:<instance id>`.

## 4. Applying

```
terraform init
terraform apply \
  -var region=us-west -var aws_region=us-west-2 \
  -var relay_nodes_url=https://relay.example.org:8445 -var "org_ca_pem=$(cat ca.crt)" \
  -var meet_linux_script_url=https://downloads.example.org/lucid/meet-linux.sh -var meet_linux_script_sha256=<sha256> \
  -var node_domain=nodes.us-west.example.org -var tls_secret_arn=<secret ARN> -var route53_zone_id=<zone id> \
  -var federation_issuer_url=<issuer URL> -var federation_subject=<subject> \
  -var media_capacity=2 -var media_max_capacity=12 -var turn_capacity=1 -var turn_max_capacity=4
```

A second region in the same account: `-var create_shared=false` (the OIDC provider and both roles exist; this region
attaches its own policies). Keep the state in an encrypted remote backend: it holds the Redis AUTH token.

## 5. Parameters

| Parameter | Meaning | Default |
| --- | --- | --- |
| `region` | Lucid region name: relay.json `region`, the `media_pools` key, the policy region. | required |
| `aws_region` | AWS region of everything here; the policy's `provider.region`. | required |
| `name_prefix` | Prefix of the resource names (at most 24 characters). | `lucid-<region>` |
| `create_shared` | Create the OIDC provider and the capacity and node roles (first region of an account). | `true` |
| `capacity_role_name` | The relay's role (relay.json `aws.role_arn`). | `lucid-meet-capacity` |
| `node_role_name` | The nodes' role (relay.json `aws.node_role`). | `lucid-meet-node` |
| `relay_nodes_url` | The relay's nodes port as nodes reach it (relay.json `nodes_public`), `https://host:port`. | required |
| `org_ca_pem` | The organization CA certificate (PEM). Public. | required |
| `meet_linux_script_url` | HTTPS URL of the pinned `meet-linux.sh`. | required |
| `meet_linux_script_sha256` | Its SHA-256 (hex). | required |
| `node_domain` | DNS domain of the node names. | required |
| `tls_secret_arn` | Secrets Manager secret with the wildcard certificate and key (one PEM text). | required |
| `route53_zone_id` | Hosted zone of `node_domain` for the pool A records; empty: make them yourself. | `""` |
| `vpc_cidr` | VPC address space (subnets are /24s cut from it). | `10.50.0.0/16` |
| `client_cidrs` | Sources allowed to the media and TURN ports. | `["0.0.0.0/0"]` |
| `ami_id` | Node AMI; empty: the newest Canonical Ubuntu 24.04 (x86_64). | `""` |
| `ssh_key_name` | EC2 key pair; empty: none. | `""` |
| `media_instance_type` | Media node type (size C of the operator guide). | `c6i.2xlarge` |
| `media_capacity` | Media instances at the first apply: the policy's `media.min`. | `2` |
| `media_max_capacity` | The policy's `media.max`: group maximum and media Elastic IPs (1 to 16). | `12` |
| `turn_instance_type` | TURN node type. | `c6i.xlarge` |
| `turn_capacity` | TURN instances at the first apply: the policy's `turn.min`. | `1` |
| `turn_max_capacity` | The policy's `turn.max`: group maximum and TURN Elastic IPs (1 to 16). | `4` |
| `redis_node_type` | ElastiCache node type. | `cache.m7g.large` |
| `federation_issuer_url` | Issuer URL (`iss`) of the relay's token. | required |
| `federation_subject` | Its subject (`sub`). | required |
| `federation_audience` | Its audience (`aud`). | `sts.amazonaws.com` |
| `federation_thumbprints` | Issuer certificate thumbprints for the OIDC provider; empty: AWS's trust store. | `[]` |

Keep the policy's `media.max` and `turn.max` at or below the pools' maximums: a group never holds more instances than
its pool has addresses.

## 6. Outputs and where each goes

| Output | Goes to |
| --- | --- |
| `capacity_role_arn` | relay.json `aws.role_arn` |
| `node_role_name` | relay.json `aws.node_role` |
| `policy_provider` | the capacity policy's `regions.<region>.provider` |
| `redis_address` | relay.json `media_pools.<region>.address`, with `"tls": true` |
| `redis_auth_secret_arn` | the relay's `password_file` (below) |
| `media_addresses`, `turn_addresses` | the DNS A records (made already with `route53_zone_id`) |

On the relay host:

```
aws secretsmanager get-secret-value --secret-id <redis_auth_secret_arn> --query SecretString --output text \
  >/etc/lucid-meet/redis-us-west.pw
chmod 600 /etc/lucid-meet/redis-us-west.pw
```

relay.json:

```json
"nodes_port": 8445,
"nodes_public": "https://relay.example.org:8445",
"media_pools": {
  "us-west": {"address": "<redis_address>", "tls": true, "password_file": "/etc/lucid-meet/redis-us-west.pw"}
},
"aws": {"role_arn": "<capacity_role_arn>", "token_file": "/run/lucid-meet/aws-token",
        "attest_ca": "/etc/lucid-meet/aws-identity-rsa2048.pem", "node_role": "<node_role_name>"}
```

The policy region (signed by the organization root):

```json
"us-west": {"relay": {"min": 0, "max": 1}, "media": {"min": 2, "max": 12}, "turn": {"min": 1, "max": 4}, "mode": "auto",
            "provider": {"kind": "aws", "account": "<12 digits>", "region": "us-west-2",
                         "auto_scaling_groups": {"media": "lucid-us-west-media", "turn": "lucid-us-west-turn"}}}
```

## 7. Permissions and why

The capacity role (the relay, through `AssumeRoleWithWebIdentity`; its trust policy names the issuer, the subject and
the audience):

| Action | Resource | Why |
| --- | --- | --- |
| `autoscaling:SetDesiredCapacity` | this region's two groups | set the desired count (`HonorCooldown=false`; the controller keeps its own cooldown) |
| `autoscaling:TerminateInstanceInAutoScalingGroup` | this region's two groups | terminate a drained node with `ShouldDecrementDesiredCapacity=true` |
| `ec2:DescribeInstances` | `*` (no resource-level permissions exist) | a join's state, owner, zone and group tag |

The relay never passes a role and never launches an instance itself: Auto Scaling launches with the group's launch
template under its service-linked role. The node role (EC2 only):

| Action | Resource | Why |
| --- | --- | --- |
| `secretsmanager:GetSecretValue` | `tls_secret_arn` | the node certificate at first boot |
| `ec2:DescribeAddresses` | `*` | find a free address of the pool |
| `ec2:AssociateAddress` | Elastic IPs, instances and network interfaces tagged with this region's pools | take a pool address |

Its sessions are the second proof of the attested join; it needs no right for that (STS `GetCallerIdentity` needs
none).

The relay gets its token as on Azure (`deploy/azure/README.md` section 8): the organization's issuer writes a
short-lived JWT for `federation_subject` with audience `federation_audience` to `aws.token_file`, and the relay
exchanges it at `sts.<region>.amazonaws.com` (`AssumeRoleWithWebIdentity`, one hour) and renews it 5 minutes before it
ends. A refused token or API call (`AccessDenied`) stops automatic mode in that region with a console alert until an
admin presses Resume.

## 8. AWS's public certificate (relay.json `aws.attest_ca`)

The `rsa2048` signature is made with a key AWS publishes as a self-signed certificate per region (and per partition).
Download the RSA-2048 certificate of each region you run nodes in from the EC2 User Guide, "Verify the instance
identity document" (AWS public certificates), check it against a document from any instance of the region, and put
all of them in one PEM file:

```
TOKEN=$(curl -s -X PUT http://169.254.169.254/latest/api/token -H 'X-aws-ec2-metadata-token-ttl-seconds: 60')
curl -s -H "X-aws-ec2-metadata-token: $TOKEN" http://169.254.169.254/latest/dynamic/instance-identity/rsa2048 |
  (echo '-----BEGIN PKCS7-----'; cat; echo; echo '-----END PKCS7-----') >rsa2048.p7
openssl smime -verify -in rsa2048.p7 -inform PEM -certfile aws-us-west-2-rsa2048.pem -noverify >/dev/null
```

The relay trusts the certificate's key, not a chain; a region missing from the file makes its joins fail (403, the
instance identity document is not signed by AWS) until it is added.

## 9. Validating

```
terraform fmt -check -recursive
terraform init -backend=false
terraform validate
```

They check the files only; nothing here calls AWS.
