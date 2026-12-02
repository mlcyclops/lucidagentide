// The region's network (contract SC-1d; SC-1b ports, section 3.4 of the operator guide): one virtual network with a
// media subnet, a TURN subnet and a Redis subnet (the managed Redis's private endpoint), each behind its own network
// security group. The groups sit on the subnets, never on the scale sets' network interfaces, so a scale-out needs
// only the subnet join right. Nothing but the SC-1b ports is open: LiveKit's metrics port (TCP 6789) is refused
// outright, and Redis (Azure Managed Redis) takes TLS on 10000 from the media subnet only.

@description('Azure location of the network.')
param location string

@description('Prefix of the resource names.')
param namePrefix string

@description('Address space of the virtual network.')
param vnetAddressPrefix string

@description('Address range of the media subnet.')
param mediaSubnetPrefix string

@description('Address range of the TURN subnet.')
param turnSubnetPrefix string

@description('Address range of the Redis (private endpoint) subnet.')
param redisSubnetPrefix string

@description('Source of call traffic to the media and TURN ports: * (anyone) or the address ranges of the region\'s people.')
param clientAddressPrefixes array

@description('Object (principal) id of the capacity adapter identity.')
param adapterPrincipalId string

@description('Role definition id of the subnet join role.')
param subnetJoinRoleId string

var callSources = contains(clientAddressPrefixes, '*') ? { sourceAddressPrefix: '*' } : { sourceAddressPrefixes: clientAddressPrefixes }

var denyRest = [
  {
    name: 'deny-livekit-metrics'
    properties: {
      priority: 200
      direction: 'Inbound'
      access: 'Deny'
      protocol: 'Tcp'
      sourceAddressPrefix: '*'
      sourcePortRange: '*'
      destinationAddressPrefix: '*'
      destinationPortRange: '6789'
    }
  }
  {
    name: 'deny-all-other-inbound'
    properties: {
      priority: 4000
      direction: 'Inbound'
      access: 'Deny'
      protocol: '*'
      sourceAddressPrefix: '*'
      sourcePortRange: '*'
      destinationAddressPrefix: '*'
      destinationPortRange: '*'
    }
  }
]

var mediaAllow = [
  { name: 'allow-livekit-tls', protocol: 'Tcp', ports: '7443', priority: 300 }
  { name: 'allow-livekit-rtc-tcp', protocol: 'Tcp', ports: '7881', priority: 310 }
  { name: 'allow-livekit-rtc-udp', protocol: 'Udp', ports: '50000-60000', priority: 320 }
]

var turnAllow = [
  { name: 'allow-turn-udp', protocol: 'Udp', ports: '3478', priority: 300 }
  { name: 'allow-turn-tcp', protocol: 'Tcp', ports: '3478', priority: 310 }
  { name: 'allow-turns-tls', protocol: 'Tcp', ports: '5349', priority: 320 }
  { name: 'allow-turn-relay-udp', protocol: 'Udp', ports: '49160-49260', priority: 330 }
]

resource mediaNsg 'Microsoft.Network/networkSecurityGroups@2024-05-01' = {
  name: '${namePrefix}-media-nsg'
  location: location
  properties: {
    securityRules: concat(map(mediaAllow, r => {
      name: r.name
      properties: union({
        priority: r.priority
        direction: 'Inbound'
        access: 'Allow'
        protocol: r.protocol
        sourcePortRange: '*'
        destinationAddressPrefix: mediaSubnetPrefix
        destinationPortRange: r.ports
      }, callSources)
    }), denyRest)
  }
}

resource turnNsg 'Microsoft.Network/networkSecurityGroups@2024-05-01' = {
  name: '${namePrefix}-turn-nsg'
  location: location
  properties: {
    securityRules: concat(map(turnAllow, r => {
      name: r.name
      properties: union({
        priority: r.priority
        direction: 'Inbound'
        access: 'Allow'
        protocol: r.protocol
        sourcePortRange: '*'
        destinationAddressPrefix: turnSubnetPrefix
        destinationPortRange: r.ports
      }, callSources)
    }), denyRest)
  }
}

resource redisNsg 'Microsoft.Network/networkSecurityGroups@2024-05-01' = {
  name: '${namePrefix}-redis-nsg'
  location: location
  properties: {
    securityRules: [
      {
        name: 'allow-redis-tls-from-media'
        properties: {
          priority: 300
          direction: 'Inbound'
          access: 'Allow'
          protocol: 'Tcp'
          sourceAddressPrefix: mediaSubnetPrefix
          sourcePortRange: '*'
          destinationAddressPrefix: redisSubnetPrefix
          destinationPortRange: '10000'
        }
      }
      {
        name: 'deny-all-other-inbound'
        properties: {
          priority: 4000
          direction: 'Inbound'
          access: 'Deny'
          protocol: '*'
          sourceAddressPrefix: '*'
          sourcePortRange: '*'
          destinationAddressPrefix: '*'
          destinationPortRange: '*'
        }
      }
    ]
  }
}

resource vnet 'Microsoft.Network/virtualNetworks@2024-05-01' = {
  name: '${namePrefix}-vnet'
  location: location
  properties: {
    addressSpace: {
      addressPrefixes: [
        vnetAddressPrefix
      ]
    }
    subnets: [
      {
        name: 'media'
        properties: {
          addressPrefix: mediaSubnetPrefix
          networkSecurityGroup: {
            id: mediaNsg.id
          }
          defaultOutboundAccess: false
        }
      }
      {
        name: 'turn'
        properties: {
          addressPrefix: turnSubnetPrefix
          networkSecurityGroup: {
            id: turnNsg.id
          }
          defaultOutboundAccess: false
        }
      }
      {
        name: 'redis'
        properties: {
          addressPrefix: redisSubnetPrefix
          networkSecurityGroup: {
            id: redisNsg.id
          }
          // The network security group applies to the private endpoint only with its network policies on.
          privateEndpointNetworkPolicies: 'Enabled'
          defaultOutboundAccess: false
        }
      }
    ]
  }

  resource media 'subnets' existing = {
    name: 'media'
  }

  resource turn 'subnets' existing = {
    name: 'turn'
  }

  resource redis 'subnets' existing = {
    name: 'redis'
  }
}

resource mediaSubnetJoin 'Microsoft.Authorization/roleAssignments@2022-04-01' = {
  name: guid(vnet::media.id, adapterPrincipalId, subnetJoinRoleId)
  scope: vnet::media
  properties: {
    roleDefinitionId: subnetJoinRoleId
    principalId: adapterPrincipalId
    principalType: 'ServicePrincipal'
  }
}

resource turnSubnetJoin 'Microsoft.Authorization/roleAssignments@2022-04-01' = {
  name: guid(vnet::turn.id, adapterPrincipalId, subnetJoinRoleId)
  scope: vnet::turn
  properties: {
    roleDefinitionId: subnetJoinRoleId
    principalId: adapterPrincipalId
    principalType: 'ServicePrincipal'
  }
}

@description('Resource id of the virtual network.')
output vnetId string = vnet.id

@description('Resource id of the media subnet.')
output mediaSubnetId string = vnet::media.id

@description('Resource id of the TURN subnet.')
output turnSubnetId string = vnet::turn.id

@description('Resource id of the Redis subnet.')
output redisSubnetId string = vnet::redis.id
