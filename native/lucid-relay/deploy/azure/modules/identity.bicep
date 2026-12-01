// The capacity adapter's identity (contract SC-1d, P4: no stored secret). A user-assigned managed identity that the
// relay signs in as through workload identity federation (its OIDC issuer's short-lived token, relay.json
// azure.token_file), and the custom roles holding exactly the rights the adapter's ARM calls need. The role
// assignments are made at each scale set (scaleset.bicep), each node subnet (network.bicep) and each public IP prefix
// (scaleset.bicep).

@description('Azure location of the identity.')
param location string

@description('Prefix of the resource names.')
param namePrefix string

@description('Issuer URL of the organization\'s OIDC issuer whose token the relay presents (the iss claim).')
param federationIssuer string

@description('Subject of that token (the sub claim), for example system:serviceaccount:lucid:relay.')
param federationSubject string

resource adapter 'Microsoft.ManagedIdentity/userAssignedIdentities@2023-01-31' = {
  name: '${namePrefix}-capacity'
  location: location
}

resource federation 'Microsoft.ManagedIdentity/userAssignedIdentities/federatedIdentityCredentials@2023-01-31' = {
  parent: adapter
  name: 'lucid-relay'
  properties: {
    issuer: federationIssuer
    subject: federationSubject
    audiences: [
      'api://AzureADTokenExchange'
    ]
  }
}

// At each scale set: set the desired count, delete one drained instance, list the instances for the join lookup.
resource scaleSetRole 'Microsoft.Authorization/roleDefinitions@2022-04-01' = {
  name: guid(resourceGroup().id, namePrefix, 'lucid-capacity-scale-set')
  properties: {
    roleName: 'Lucid capacity scale set operator (${namePrefix}, ${uniqueString(resourceGroup().id)})'
    description: 'Lucid Meeting Hub capacity adapter: set the capacity of a scale set, delete one of its instances, read its instances.'
    type: 'CustomRole'
    permissions: [
      {
        actions: [
          'Microsoft.Compute/virtualMachineScaleSets/read'
          'Microsoft.Compute/virtualMachineScaleSets/write'
          'Microsoft.Compute/virtualMachineScaleSets/delete/action'
          'Microsoft.Compute/virtualMachineScaleSets/virtualMachines/read'
          'Microsoft.Compute/virtualMachineScaleSets/virtualMachines/instanceView/read'
        ]
        notActions: []
      }
    ]
    assignableScopes: [
      resourceGroup().id
    ]
  }
}

// At each node subnet: a scale-out puts the new instance's network interface on the subnet the model references.
resource subnetJoinRole 'Microsoft.Authorization/roleDefinitions@2022-04-01' = {
  name: guid(resourceGroup().id, namePrefix, 'lucid-capacity-subnet-join')
  properties: {
    roleName: 'Lucid capacity subnet join (${namePrefix}, ${uniqueString(resourceGroup().id)})'
    description: 'Lucid Meeting Hub capacity adapter: join a scale set instance to the node subnet its model references.'
    type: 'CustomRole'
    permissions: [
      {
        actions: [
          'Microsoft.Network/virtualNetworks/subnets/join/action'
        ]
        notActions: []
      }
    ]
    assignableScopes: [
      resourceGroup().id
    ]
  }
}

// At each public IP prefix: a scale-out takes the new instance's public IP from the prefix the model references.
resource prefixJoinRole 'Microsoft.Authorization/roleDefinitions@2022-04-01' = {
  name: guid(resourceGroup().id, namePrefix, 'lucid-capacity-prefix-join')
  properties: {
    roleName: 'Lucid capacity public IP prefix join (${namePrefix}, ${uniqueString(resourceGroup().id)})'
    description: 'Lucid Meeting Hub capacity adapter: give a scale set instance a public IP from the prefix its model references.'
    type: 'CustomRole'
    permissions: [
      {
        actions: [
          'Microsoft.Network/publicIPPrefixes/join/action'
        ]
        notActions: []
      }
    ]
    assignableScopes: [
      resourceGroup().id
    ]
  }
}

@description('Object (principal) id of the adapter identity, for the role assignments.')
output principalId string = adapter.properties.principalId

@description('Client id of the adapter identity: relay.json azure.client_id.')
output clientId string = adapter.properties.clientId

@description('Tenant of the adapter identity: relay.json azure.tenant.')
output tenantId string = adapter.properties.tenantId

@description('Role definition id of the scale set role.')
output scaleSetRoleId string = subscriptionResourceId('Microsoft.Authorization/roleDefinitions', scaleSetRole.name)

@description('Role definition id of the subnet join role.')
output subnetJoinRoleId string = subscriptionResourceId('Microsoft.Authorization/roleDefinitions', subnetJoinRole.name)

@description('Role definition id of the public IP prefix join role.')
output prefixJoinRoleId string = subscriptionResourceId('Microsoft.Authorization/roleDefinitions', prefixJoinRole.name)
