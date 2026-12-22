{{/*
Expand the name of the chart.
*/}}
{{- define "tor-operator.name" -}}
{{- default .Chart.Name .Values.nameOverride | trunc 63 | trimSuffix "-" }}
{{- end }}

{{/*
Create a default fully qualified app name.
We truncate at 63 chars because some Kubernetes name fields are limited to this (by the DNS naming spec).
If release name contains chart name it will be used as a full name.
*/}}
{{- define "tor-operator.fullname" -}}
{{- if .Values.fullnameOverride }}
{{- .Values.fullnameOverride | trunc 63 | trimSuffix "-" }}
{{- else }}
{{- $name := default .Chart.Name .Values.nameOverride }}
{{- if contains $name .Release.Name }}
{{- .Release.Name | trunc 63 | trimSuffix "-" }}
{{- else }}
{{- printf "%s-%s" .Release.Name $name | trunc 63 | trimSuffix "-" }}
{{- end }}
{{- end }}
{{- end }}

{{/*
Create chart name and version as used by the chart label.
*/}}
{{- define "tor-operator.chart" -}}
{{- printf "%s-%s" .Chart.Name .Chart.Version | replace "+" "_" | trunc 63 | trimSuffix "-" }}
{{- end }}

{{/*
Common labels
*/}}
{{- define "tor-operator.labels" -}}
helm.sh/chart: {{ include "tor-operator.chart" . }}
{{ include "tor-operator.selectorLabels" . }}
{{- if .Chart.AppVersion }}
app.kubernetes.io/version: {{ .Chart.AppVersion | quote }}
{{- end }}
app.kubernetes.io/managed-by: {{ .Release.Service }}
{{- end }}

{{/*
Selector labels
*/}}
{{- define "tor-operator.selectorLabels" -}}
app.kubernetes.io/name: {{ include "tor-operator.name" . }}
app.kubernetes.io/instance: {{ .Release.Name }}
{{- end }}

{{/*
Create the name of the service account to use
*/}}
{{- define "tor-operator.serviceAccountName" -}}
{{- if .Values.serviceAccount.create }}
{{- default (include "tor-operator.fullname" .) .Values.serviceAccount.name }}
{{- else }}
{{- default "default" .Values.serviceAccount.name }}
{{- end }}
{{- end }}

{{/*
The operator's image
*/}}
{{- define "tor-operator.image" -}}
{{ print .Values.image.repository ":" (.Values.image.tag | default .Chart.AppVersion) | quote }}
{{- end }}

{{/*
The start of the names of the test's resources, so that the longest has at most 63 characters
*/}}
{{- define "tor-operator.testFullname" -}}
{{- include "tor-operator.fullname" . | trunc 36 | trimSuffix "-" }}
{{- end }}

{{/*
Names of the test's resources
*/}}
{{- define "tor-operator.testServiceName" -}}
{{ include "tor-operator.testFullname" . }}-test
{{- end }}

{{- define "tor-operator.testOnionKeyName" -}}
{{ include "tor-operator.testFullname" . }}-test-tor-ingress-onion-key
{{- end }}

{{- define "tor-operator.testTorIngressName" -}}
{{ include "tor-operator.testFullname" . }}-test-tor-ingress
{{- end }}

{{- define "tor-operator.testTorProxyName" -}}
{{ include "tor-operator.testFullname" . }}-test-tor-proxy
{{- end }}

{{/*
Resources of the test's containers
*/}}
{{- define "tor-operator.testResources" -}}
{{- with .Values.tests.resources }}
resources:
  {{- toYaml . | nindent 2 }}
{{- end }}
{{- end }}

{{/*
Scheduling of the test's pods
*/}}
{{- define "tor-operator.testScheduling" -}}
{{- with .Values.tests.affinity }}
affinity:
  {{- toYaml . | nindent 2 }}
{{- end }}
{{- with .Values.tests.nodeSelector }}
nodeSelector:
  {{- toYaml . | nindent 2 }}
{{- end }}
{{- with .Values.tests.tolerations }}
tolerations:
  {{- toYaml . | nindent 2 }}
{{- end }}
{{- end }}
