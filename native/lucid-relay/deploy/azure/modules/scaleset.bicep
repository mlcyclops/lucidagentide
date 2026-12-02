// One node pool of a region (contract SC-1d): a Linux Uniform scale set of media or TURN nodes. No load balancer
// (operator guide 3.4): each instance has its own public IP, taken from a public IP prefix so that every address the
// pool can ever use is known in advance and carries a DNS name the organization made once. The capacity adapter (the
// relay) sets the count and deletes drained instances; the upgrade policy is manual so the relay alone decides when an
// instance goes away, and overprovisioning is off so no extra instance ever attempts a join.
//
// cloud-init writes node-bootstrap.sh with its settings and the organization CA and runs it once per instance: it
// fetches the node's TLS certificate from Key Vault with the scale set's system-assigned identity, downloads the
// pinned meet-linux.sh, checks its SHA-256 and runs it with --attest azure.

@description('Azure location of the scale set.')
param location string

@description('Prefix of the resource names.')
param namePrefix string

@description('Node role of the pool.')
@allowed([
  'media'
  'turn'
])
param role string

@description('Lucid region name (relay.json region and media_pools key).')
param region string

@description('Virtual machine size of the instances.')
param vmSize string

@description('Instance count at deployment: the capacity policy minimum of the pool.')
@minValue(1)
param capacity int

@description('The capacity policy maximum of the pool; sizes the public IP prefix (at most 16 addresses).')
@minValue(1)
@maxValue(16)
param maxCapacity int

@description('Resource id of the subnet of the pool.')
param subnetId string

@description('Linux administrator user name of the instances.')
param adminUsername string

@description('SSH public key of the administrator (OpenSSH format).')
param adminSshPublicKey string

@description('Settings of node-bootstrap.sh (no secrets).')
param bootstrapSettings object

@description('The organization CA certificate (PEM) the node checks the relay\'s nodes port with.')
param orgCaPem string

@description('Object (principal) id of the capacity adapter identity.')
param adapterPrincipalId string

@description('Role definition id of the scale set role.')
param scaleSetRoleId string

@description('Role definition id of the public IP prefix join role.')
param prefixJoinRoleId string

// The smallest IPv4 prefix (/31 to /28) holding maxCapacity addresses.
var prefixLength = maxCapacity <= 2 ? 31 : (maxCapacity <= 4 ? 30 : (maxCapacity <= 8 ? 29 : 28))

// Reader: lets an instance look up its own public IP in Azure Resource Manager when IMDS does not list it.
var readerRoleId = subscriptionResourceId('Microsoft.Authorization/roleDefinitions', 'acdd72a7-3385-48ef-bd42-f606fba81ae7')

// The bootstrap settings with the pool's role and region (written to /etc/lucid-bootstrap/env.json).
var bootstrapEnv = base64(string(union(bootstrapSettings, {
  role: role
  region: region
})))

var cloudInit = join([
  '#cloud-config'
  'package_update: true'
  'packages:'
  '  - jq'
  '  - curl'
  '  - openssl'
  'write_files:'
  '  - path: /etc/lucid-bootstrap/env.json'
  '    permissions: \'0600\''
  '    encoding: b64'
  '    content: ${bootstrapEnv}'
  '  - path: /etc/lucid-bootstrap/ca.crt'
  '    permissions: \'0644\''
  '    encoding: b64'
  '    content: ${base64(orgCaPem)}'
  '  - path: /usr/local/sbin/lucid-node-bootstrap'
  '    permissions: \'0755\''
  '    encoding: b64'
  '    content: ${base64(loadTextContent('../node-bootstrap.sh'))}'
  'runcmd:'
  '  - [/bin/bash, -c, "/usr/local/sbin/lucid-node-bootstrap >>/var/log/lucid-node-bootstrap.log 2>&1"]'
  ''
], '\n')

resource prefix 'Microsoft.Network/publicIPPrefixes@2024-05-01' = {
  name: '${namePrefix}-${role}-ips'
  location: location
  sku: {
    name: 'Standard'
    tier: 'Regional'
  }
  properties: {
    prefixLength: prefixLength
    publicIPAddressVersion: 'IPv4'
  }
}

resource vmss 'Microsoft.Compute/virtualMachineScaleSets@2024-07-01' = {
  name: '${namePrefix}-${role}'
  location: location
  sku: {
    name: vmSize
    tier: 'Standard'
    capacity: capacity
  }
  identity: {
    type: 'SystemAssigned'
  }
  properties: {
    orchestrationMode: 'Uniform'
    overprovision: false
    upgradePolicy: {
      mode: 'Manual'
    }
    virtualMachineProfile: {
      osProfile: {
        computerNamePrefix: 'lucid${role}'
        adminUsername: adminUsername
        customData: base64(cloudInit)
        linuxConfiguration: {
          disablePasswordAuthentication: true
          ssh: {
            publicKeys: [
              {
                path: '/home/${adminUsername}/.ssh/authorized_keys'
                keyData: adminSshPublicKey
              }
            ]
          }
        }
      }
      storageProfile: {
        imageReference: {
          publisher: 'Canonical'
          offer: 'ubuntu-24_04-lts'
          sku: 'server'
          version: 'latest'
        }
        osDisk: {
          createOption: 'FromImage'
          caching: 'ReadWrite'
          diskSizeGB: 64
          managedDisk: {
            storageAccountType: 'Premium_LRS'
          }
        }
      }
      securityProfile: {
        securityType: 'TrustedLaunch'
        uefiSettings: {
          secureBootEnabled: true
          vTpmEnabled: true
        }
      }
      diagnosticsProfile: {
        bootDiagnostics: {
          enabled: true
        }
      }
      networkProfile: {
        networkInterfaceConfigurations: [
          {
            name: 'nic'
            properties: {
              primary: true
              enableAcceleratedNetworking: true
              ipConfigurations: [
                {
                  name: 'ipconfig'
                  properties: {
                    primary: true
                    subnet: {
                      id: subnetId
                    }
                    publicIPAddressConfiguration: {
                      name: 'pip'
                      sku: {
                        name: 'Standard'
                        tier: 'Regional'
                      }
                      properties: {
                        idleTimeoutInMinutes: 30
                        deleteOption: 'Delete'
                        publicIPPrefix: {
                          id: prefix.id
                        }
                        dnsSettings: {
                          domainNameLabel: toLower('${namePrefix}-${role}-${uniqueString(resourceGroup().id)}')
                        }
                      }
                    }
                  }
                }
              ]
            }
          }
        ]
      }
    }
  }
}

resource adapterOnScaleSet 'Microsoft.Authorization/roleAssignments@2022-04-01' = {
  name: guid(vmss.id, adapterPrincipalId, scaleSetRoleId)
  scope: vmss
  properties: {
    roleDefinitionId: scaleSetRoleId
    principalId: adapterPrincipalId
    principalType: 'ServicePrincipal'
  }
}

resource adapterOnPrefix 'Microsoft.Authorization/roleAssignments@2022-04-01' = {
  name: guid(prefix.id, adapterPrincipalId, prefixJoinRoleId)
  scope: prefix
  properties: {
    roleDefinitionId: prefixJoinRoleId
    principalId: adapterPrincipalId
    principalType: 'ServicePrincipal'
  }
}

resource instancesReadOwnScaleSet 'Microsoft.Authorization/roleAssignments@2022-04-01' = {
  name: guid(vmss.id, readerRoleId)
  scope: vmss
  properties: {
    roleDefinitionId: readerRoleId
    principalId: vmss.identity.principalId
    principalType: 'ServicePrincipal'
  }
}

@description('Resource id of the scale set: the capacity policy provider.scale_sets entry.')
output scaleSetId string = vmss.id

@description('Object (principal) id of the scale set\'s system-assigned identity (Key Vault access).')
output instancePrincipalId string = vmss.identity.principalId

@description('Resource id of the public IP prefix.')
output prefixId string = prefix.id

@description('The public IP prefix (CIDR): one DNS A record per address.')
output publicIpPrefix string = prefix.properties.ipPrefix
