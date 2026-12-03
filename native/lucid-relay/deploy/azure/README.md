# Azure capacity for one Meeting Hub region (SC-1d)

Contract SC-1 revision 6, SC-1d (sections 2.3, 2.4, 3, 7; P2, P4, P24, P26). These Bicep files build one region's
media and TURN pools on Azure so that the relay's capacity controller can grow and shrink them by itself, and new
instances join the relay without a join code (`meet-linux.sh --attest azure`). Read `docs/media-pools-sc1b.md` first:
everything there (ports, sizing, drain and remove) still holds.

The SC-1d Azure test deployed these files into a test subscription (with the fixes it found, now in them) and scaled a
media pool out and in through the relay. Deploy into a test subscription first all the same.

## 1. What each file creates

| File | Creates |
| --- | --- |
| `main.bicep` | The entry point, one deployment per region into the region's own resource group. Wires the modules below and returns the outputs of section 6. |
| `modules/identity.bicep` | The capacity adapter's user-assigned managed identity `<namePrefix>-capacity`, its federated identity credential (issuer, subject, audience `api://AzureADTokenExchange`), and three custom roles (section 7). |
| `modules/network.bicep` | The virtual network `<namePrefix>-vnet` with the subnets `media`, `turn` and `redis`, one network security group per subnet with exactly the SC-1b ports, and the subnet join role assignments of the adapter on the media and TURN subnets. |
| `modules/scaleset.bicep` | Used twice (media, TURN): a public IP prefix `<namePrefix>-<role>-ips`, a Linux Uniform scale set `<namePrefix>-<role>` (manual upgrade policy, overprovisioning off, Ubuntu 24.04, Trusted Launch, a system-assigned identity, a public IP per instance from the prefix with a DNS label, no load balancer), its cloud-init, and the role assignments at the scale set and the prefix. |
| `modules/redis.bicep` | Azure Managed Redis `<namePrefix>-redis-<hash>` (`Microsoft.Cache/redisEnterprise`) with one database `default` (TLS only on port 10000, TLS 1.2 or later, Enterprise clustering policy, access key authentication, public network access off), its private endpoint in the `redis` subnet and the private DNS zone `privatelink.redis.azure.net` linked to the virtual network. Azure no longer creates Azure Cache for Redis. |
| `modules/keyvault-access.bicep` | Deployed into the Key Vault's resource group: Key Vault Secrets User for both scale sets' identities on the node certificate's secret only. |
| `node-bootstrap.sh` | Not a resource: the instance bootstrap that cloud-init writes to `/usr/local/sbin/lucid-node-bootstrap` and runs once per instance (section 3). |

### Network security groups

| Subnet | Inbound allowed | Refused |
| --- | --- | --- |
| `media` | TCP 7443 (LiveKit behind Caddy), TCP 7881, UDP 50000 to 60000, from `clientAddressPrefixes` | TCP 6789 (LiveKit metrics) explicitly, everything else |
| `turn` | UDP and TCP 3478, TCP 5349, UDP 49160 to 49260, from `clientAddressPrefixes` | TCP 6789 explicitly, everything else |
| `redis` | TCP 10000 (Redis over TLS) from the media subnet only | everything else |

No SSH rule exists. Reach an instance through Azure Bastion (or add a rule for your management range yourself).
Outbound traffic leaves through each instance's own public IP: the instances need the relay's nodes port, the
Ubuntu archive, GitHub (the pinned LiveKit release), Key Vault, Azure Resource Manager and the `meetLinuxScriptUrl`
host.

## 2. Before you deploy

1. **The installer.** Publish the `meet-linux.sh` of the relay release you run at an HTTPS URL the instances reach
   (for example a blob in a storage account, or your release mirror) and take its SHA-256
   (`sha256sum meet-linux.sh`). An instance refuses any file with another hash.
2. **The node names and their certificate.** `meet-linux.sh` takes a certificate file pair (`--tls-cert`,
   `--tls-key`) and has no ACME option, so the nodes take a certificate you keep in Key Vault:
   - Pick a DNS domain for the region's nodes, for example `nodes.us-east.example.org` (`nodeDomain`). Each instance
     serves as `ip-<a>-<b>-<c>-<d>.<nodeDomain>`, named after its public IP. The public IPs come from the two
     public IP prefixes this deployment makes, so every address a pool can ever use is known after the first
     deployment, and you create the DNS A records once (section 4). A name never points at an address outside your
     prefixes, so a scale-in leaves no dangling record.
   - Put a publicly trusted wildcard certificate for `*.<nodeDomain>` with its private key in a Key Vault that uses
     Azure role-based access control (`enableRbacAuthorization: true`), as a Key Vault certificate (PKCS #12 or PEM;
     a PEM must list the leaf certificate first, then the issuing CAs). A certificate issued through Key Vault's
     integrated CAs renews itself; an imported one you renew yourself.
   - Each instance fetches the newest version at its first boot with its scale set's managed identity, checks that it
     covers its name and is valid for at least a day, and passes the certificate (leaf plus chain) and key to
     `meet-linux.sh`. A running node keeps the certificate it booted with: before that certificate expires, replace
     the region's nodes (drain and remove each in the Admin Console; new instances fetch the renewed version).
   - Apps reach LiveKit and `turns:` with their system roots, so the certificate must chain to a public root (or to
     `sfu_ca` under the government profile, as in SC-1b).
   Azure's own per-instance names (`...cloudapp.azure.com`, from the DNS label each instance's public IP carries) are
   left for diagnostics: no public CA issues a wildcard under `cloudapp.azure.com`.
3. **The organization CA** (PEM): the same `ca.crt` a code join uses (`--ca`). The instances check the relay's nodes
   port with it.
4. **The relay's OIDC issuer** (section 8): its issuer URL and the subject of the token the relay presents.
5. **Who deploys**: Owner on the region's resource group (or Contributor plus User Access Administrator: the
   deployment creates custom role definitions and role assignments), and the right to make role assignments on the
   Key Vault (Owner or User Access Administrator at the vault or its resource group).
6. **Quotas**: the VM family's vCPU quota in the region for the pools' maximums, and two Standard public IP prefixes.

## 3. What an instance does at its first boot

cloud-init installs `jq`, `curl` and `openssl`, writes `/etc/lucid-bootstrap/env.json` (role, region, relay URL,
script URL and SHA-256, node domain, vault and certificate name; no secret), `/etc/lucid-bootstrap/ca.crt` and the
bootstrap, then runs it, logging to `/var/log/lucid-node-bootstrap.log`:

1. Reads its private and public IPv4 address from the Instance Metadata Service (IMDS). When IMDS lists no public
   address (Standard SKU public IPs may not appear there), it reads it from Azure Resource Manager with its scale
   set's identity (Reader on its own scale set).
2. Fetches the certificate from Key Vault and checks it covers `ip-<a>-<b>-<c>-<d>.<nodeDomain>`.
3. Downloads `meetLinuxScriptUrl`, checks the SHA-256 against `meetLinuxScriptSha256`, then runs:

```
meet-linux.sh --role media|turn --region <region> --attest azure --relay <relayNodesUrl> \
  --ca /etc/lucid-bootstrap/ca.crt --host ip-<a>-<b>-<c>-<d>.<nodeDomain> \
  --external-ip <public>/<private> --tls-cert <leaf and chain> --tls-key <key>
```

`--attest azure` makes a node key and CSR, asks the relay's nodes port for a nonce bound to the key
(`POST /v1/nodes/nonce {role, region, spki_sha256}`), fetches the IMDS attested document carrying that nonce, and
joins with `POST /v1/nodes/join {attestation: {provider: "azure", nonce, document}, role, region, address,
csr_pem}`. From there it is the code join: node certificate, node agent, health reports. Retries cover the minutes
right after a deployment when role assignments are not yet in force, and a join the relay refuses for now only (403
`this instance is not running` while ARM shows the instance updating, as during an extension operation, or 503) is
asked again with a new nonce, up to 10 tries 15 s apart. A failure leaves the instance unjoined with the
reason in the log; the relay never hands it out.

## 4. Deploying

```
az group create -n lucid-us-east -l eastus
az deployment group create -g lucid-us-east -n lucid-us-east -f main.bicep \
  -p region=us-east relayNodesUrl=https://relay.example.org:8445 orgCaPem=@ca.crt \
     meetLinuxScriptUrl=https://downloads.example.org/lucid/meet-linux.sh meetLinuxScriptSha256=<sha256> \
     nodeDomain=nodes.us-east.example.org keyVaultName=<vault> keyVaultResourceGroup=<vault resource group> \
     tlsCertificateName=lucid-nodes-us-east adminSshPublicKey=@id_ed25519.pub \
     federationIssuer=<issuer URL> federationSubject=<subject> \
     mediaCapacity=2 mediaMaxCapacity=12 turnCapacity=1 turnMaxCapacity=4
```

Then create one A record per prefix address (here in an Azure DNS zone named after `nodeDomain`; any DNS provider
works the same way):

```
for o in mediaPublicIpPrefix turnPublicIpPrefix; do
  prefix=$(az deployment group show -g lucid-us-east -n lucid-us-east --query "properties.outputs.$o.value" -o tsv)
  IFS=. read -r a b c d <<<"${prefix%/*}"
  for i in $(seq 0 $(( (1 << (32 - ${prefix#*/})) - 1 ))); do
    az network dns record-set a add-record -g <dns resource group> -z nodes.us-east.example.org \
      -n "ip-$a-$b-$c-$((d + i))" -a "$a.$b.$c.$((d + i))"
  done
done
```

A redeploy sets each scale set's count to `mediaCapacity` and `turnCapacity` again: on a later redeploy pass the
current counts (`az vmss show -g lucid-us-east -n lucid-us-east-media --query sku.capacity`), or set the region's
policy `mode` to `manual` while you redeploy.

## 5. Parameters

| Parameter | Meaning | Default |
| --- | --- | --- |
| `location` | Azure location of every resource; also the policy's `provider.location`. | the resource group's location |
| `region` | Lucid region name: relay.json `region`, the `media_pools` key, the policy region (lower-case letters, digits, hyphens). | required |
| `namePrefix` | Prefix of the resource names (at most 24 characters). | `lucid-<region>` |
| `relayNodesUrl` | The relay's nodes port as nodes reach it (relay.json `nodes_public`), `https://host:port`, no path. | required |
| `orgCaPem` | The organization CA certificate (PEM) the nodes check the nodes port with. Public, not a secret. | required |
| `meetLinuxScriptUrl` | HTTPS URL of the pinned `meet-linux.sh`. | required |
| `meetLinuxScriptSha256` | Its SHA-256 (hex); any other file is refused. | required |
| `nodeDomain` | DNS domain of the node names `ip-<a>-<b>-<c>-<d>.<nodeDomain>`. | required |
| `keyVaultName` | Key Vault (role-based access control) holding the node certificate. | required |
| `keyVaultResourceGroup` | Resource group of that vault, in this subscription. | this resource group |
| `tlsCertificateName` | Key Vault certificate for `*.<nodeDomain>`. | required |
| `adminUsername` | Linux administrator of the instances. | `lucidadmin` |
| `adminSshPublicKey` | That administrator's SSH public key (OpenSSH). Public, not a secret. | required |
| `vnetAddressPrefix` | Address space of the virtual network. | `10.40.0.0/16` |
| `mediaSubnetPrefix` | Media subnet. | `10.40.1.0/24` |
| `turnSubnetPrefix` | TURN subnet. | `10.40.2.0/24` |
| `redisSubnetPrefix` | Redis private endpoint subnet. | `10.40.3.0/27` |
| `clientAddressPrefixes` | Sources allowed to the media and TURN ports: `['*']` or your people's ranges. | `['*']` |
| `mediaVmSize` | Media node size (size `C` of the operator guide, section 2). | `Standard_F8s_v2` |
| `mediaCapacity` | Media instances at deployment: the policy's `media.min` (on a redeploy, the current count). `0` starts the pool empty and the relay scales it out. | `2` |
| `mediaMaxCapacity` | The policy's `media.max`; sizes the media public IP prefix (/31 to /28, so at most 16). | `12` |
| `turnVmSize` | TURN node size. | `Standard_F4s_v2` |
| `turnCapacity` | TURN instances at deployment: the policy's `turn.min` (`0` starts the pool empty). | `1` |
| `turnMaxCapacity` | The policy's `turn.max`; sizes the TURN public IP prefix (at most 16). | `4` |
| `redisSku` | Azure Managed Redis SKU (`Balanced_B0`, `Balanced_B1`, ..., `MemoryOptimized_M10`, ...). LiveKit keeps only room and participant state there, so the smallest size is enough for most regions. | `Balanced_B0` |
| `federationIssuer` | Issuer URL (`iss`) of the token the relay presents. | required |
| `federationSubject` | Subject (`sub`) of that token. | required |

No parameter is a secret. Keep the policy's `media.max` and `turn.max` at or below `mediaMaxCapacity` and
`turnMaxCapacity`: a scale set cannot take more instances than its prefix has addresses.

## 6. Outputs and where each goes

| Output | Goes to |
| --- | --- |
| `tenantId` | relay.json `azure.tenant` |
| `clientId` | relay.json `azure.client_id` |
| `subscriptionId` | policy `regions.<region>.provider.subscription` |
| `providerLocation` | policy `regions.<region>.provider.location` |
| `mediaScaleSetId` | policy `regions.<region>.provider.scale_sets.media` |
| `turnScaleSetId` | policy `regions.<region>.provider.scale_sets.turn` |
| `redisHost`, `redisPort` | relay.json `media_pools.<region>.address` (`<redisHost>:<redisPort>`, with `"tls": true`) |
| `redisDatabaseId` | the database's `listKeys` action, for the relay's `password_file` |
| `mediaPublicIpPrefix`, `turnPublicIpPrefix` | the DNS A records of section 4 |

The Redis access key is never an output. On the relay host (`az rest` prefixes a resource id with the cloud's Azure
Resource Manager endpoint):

```
db=$(az deployment group show -g lucid-us-east -n lucid-us-east --query properties.outputs.redisDatabaseId.value -o tsv)
(umask 077; az rest --method post --url "$db/listKeys?api-version=2025-07-01" --query primaryKey -o tsv >/etc/lucid-meet/redis-us-east.pw)
```

relay.json, on the relay that runs the Admin Console and the nodes port:

```json
"region": "us-east",
"nodes_port": 8445,
"nodes_public": "https://relay.example.org:8445",
"media_pools": {
  "us-east": {"address": "<redisHost>:10000", "tls": true, "password_file": "/etc/lucid-meet/redis-us-east.pw"}
},
"azure": {"tenant": "<tenantId>", "client_id": "<clientId>",
          "token_file": "/var/run/secrets/azure/tokens/azure-identity-token",
          "attest_ca": "/etc/lucid-meet/azure-imds-ca.pem"}
```

`"tls": true` makes each media node's LiveKit speak TLS to Redis (`use_tls: true` in its `livekit.yaml`, checked
against the system roots: Azure Managed Redis has a publicly trusted certificate for `<redisHost>`); the database here
takes TLS only, on port 10000. The Enterprise clustering policy gives one endpoint, so LiveKit uses it as a single
Redis (`address`, not a cluster or Sentinel list).

The region in the capacity policy (signed by the organization root, section 2.4):

```json
"us-east": {"relay": {"min": 2, "max": 4}, "media": {"min": 2, "max": 12}, "turn": {"min": 1, "max": 4}, "mode": "auto",
            "provider": {"kind": "azure", "subscription": "<subscriptionId>", "location": "<providerLocation>",
                         "scale_sets": {"media": "<mediaScaleSetId>", "turn": "<turnScaleSetId>"}}}
```

## 7. Permissions and why

The adapter identity holds nothing at the subscription or resource group scope.

| Role (custom unless noted) | Actions | Scope | Why |
| --- | --- | --- | --- |
| Lucid capacity scale set operator | `Microsoft.Compute/virtualMachineScaleSets/read` | each scale set | read the scale set (its current count) |
| | `Microsoft.Compute/virtualMachineScaleSets/write` | | `PATCH {scaleSetId}` with `{"sku": {"capacity": N}}`: set the desired count |
| | `Microsoft.Compute/virtualMachineScaleSets/delete/action` | | `POST {scaleSetId}/delete` with one instance id: remove a drained node |
| | `Microsoft.Compute/virtualMachineScaleSets/virtualMachines/read` | | `GET {scaleSetId}/virtualMachines`: match an attested `vmId` to its instance, location and id |
| | `Microsoft.Compute/virtualMachineScaleSets/virtualMachines/instanceView/read` | | `$expand=instanceView`: the instance's power state (only running instances join) |
| Lucid capacity subnet join | `Microsoft.Network/virtualNetworks/subnets/join/action` | the media subnet and the TURN subnet | a scale-out places the new instance's network interface on the subnet the model references; Azure checks the caller's join right (linked access check) |
| Lucid capacity public IP prefix join | `Microsoft.Network/publicIPPrefixes/join/action` | the media prefix and the TURN prefix | a scale-out takes the new instance's public IP from the prefix the model references; the same linked access check |

No network security group is referenced from the scale sets' network interfaces (the groups sit on the subnets), so
the adapter needs no `networkSecurityGroups/join/action`. The scale sets' identities are system-assigned, so no
identity assign right is needed either.

The instances' own identity (each scale set's system-assigned identity) holds:

| Role (built in) | Scope | Why |
| --- | --- | --- |
| Key Vault Secrets User | the node certificate's secret only | fetch the certificate and key at first boot |
| Reader | its own scale set | look up its own public IP when IMDS lists none |

## 8. How the relay gets its federated token

The relay signs in as the adapter identity with workload identity federation; no client secret or certificate is
stored anywhere. The organization's OIDC issuer writes a short-lived JWT to relay.json `azure.token_file`, with
`iss` = `federationIssuer`, `sub` = `federationSubject` and `aud` = `api://AzureADTokenExchange`. The relay posts it
as the client assertion to `https://login.microsoftonline.com/<tenant>/oauth2/v2.0/token` (scope
`https://management.azure.com/.default`) and receives an ARM access token. Two common sources:

- **The relay runs on AKS** with workload identity: `federationIssuer` is the cluster's OIDC issuer URL
  (`az aks show --query oidcIssuerProfile.issuerUrl`), `federationSubject` is
  `system:serviceaccount:<namespace>:<service account>`, and the kubelet projects and refreshes the token at
  `/var/run/secrets/azure/tokens/azure-identity-token` (`AZURE_FEDERATED_TOKEN_FILE`) when the pod carries the label
  `azure.workload.identity/use: "true"`.
- **The organization's own issuer**: any OIDC issuer whose discovery document (`<issuer>/.well-known/openid-configuration`)
  and signing keys Microsoft Entra ID can fetch over the internet. A job on the relay host fetches a token for the
  subject above and audience `api://AzureADTokenExchange`, writes it atomically to `token_file` (mode 600, readable by
  the relay's user) and renews it well before it expires (tokens of one hour or less).

## 9. The IMDS signing chain (relay.json `azure.attest_ca`)

The attested document is a PKCS #7 signed by a certificate for `metadata.azure.com` (SAN `*.metadata.azure.com` in
the public cloud). The SC-1d Azure test saw this chain:

```
metadata.azure.com (leaf, the only certificate in the PKCS #7)
  issued by Microsoft TLS G2 RSA CA OCSP 16      (one of several issuing CAs: OCSP 02, 04, ..., 16)
  issued by Microsoft TLS RSA Root G2           (self-signed; Microsoft also has it cross-signed by DigiCert Global Root G2)
```

The relay builds the chain only from `attest_ca`, and it takes exactly one issuing CA between the leaf and a root of
the file (a self-signed certificate there). So the file must hold:

- the **self-signed Microsoft TLS RSA Root G2**, as the root. Not DigiCert Global Root G2, and not the copy of Microsoft
  TLS RSA Root G2 that DigiCert cross-signed: with DigiCert as the root, the cross-signed Microsoft root would be a
  second CA between the leaf and the root, a path the relay refuses ("the instance document is not signed by Azure");
- **every Microsoft TLS G2 RSA CA OCSP issuing CA** (OCSP 02, 04, 06, 08, 10, 12, 14 and 16, or whichever the page
  below lists today). Azure moves its signing certificates between them without notice, so a file with only the one
  you saw today stops working at the next renewal.

1. Open Microsoft's published list, Azure Certificate Authority details
   (<https://learn.microsoft.com/azure/security/fundamentals/azure-ca-details>), tab Root and Subordinate CAs, and
   download each Microsoft TLS G2 RSA CA OCSP issuing CA from its link. Check each one's SHA-1 fingerprint against the
   thumbprint the page lists.
2. That page links only the copy of Microsoft TLS RSA Root G2 that DigiCert cross-signed (`... Root G2 - xsign.crt`),
   which is the wrong one here. Download the self-signed Microsoft TLS RSA Root G2 from Microsoft's PKI repository
   (<https://www.microsoft.com/pkiops/docs/repository.htm>).
3. Convert each to PEM and check it. The root's subject and issuer must be the same (self-signed); each issuing CA's
   issuer must be the root's subject:

```
openssl x509 -inform der -in "Microsoft TLS RSA Root G2.crt" -out root-g2.pem
openssl x509 -in root-g2.pem -noout -subject -issuer -fingerprint -sha1
openssl x509 -inform der -in "Microsoft TLS G2 RSA CA OCSP 16.crt" -out ocsp16.pem
openssl x509 -in ocsp16.pem -noout -subject -issuer -fingerprint -sha1
```

4. Concatenate the issuing CAs and the root into `/etc/lucid-meet/azure-imds-ca.pem`.
5. Check it against a real document from any instance of the region:

```
curl -s -H Metadata:true --noproxy '*' 'http://169.254.169.254/metadata/attested/document?api-version=2020-09-01' |
  jq -r .signature | base64 -d >doc.p7
openssl pkcs7 -in doc.p7 -inform DER -print_certs -out signer.pem
openssl verify -CAfile /etc/lucid-meet/azure-imds-ca.pem signer.pem
```

Microsoft does not announce changes of the IMDS issuing CA to its users; it updates that page instead. Keep every
issuing CA the page lists in the file and review it when the page changes. A missing issuing CA makes every
automatic join fail (403, document not signed by Azure) until the file is updated.

## 10. Validating

```
az bicep build --file main.bicep
az bicep lint --file main.bicep
```

Both read the modules through `main.bicep`. They check the files only; nothing here calls Azure.
