# Spec Delta

## Purpose

Defines safe, truthful handling of encrypted tracks in automatic audio recordings and room-composite Egress outputs.

## ADDED Requirements

### Requirement: Automatic audio recording excludes encrypted tracks
The system SHALL NOT write encrypted audio payloads into ordinary Opus/Ogg recordings. An encrypted track SHALL be skipped without stopping eligible clear tracks in the same room.

#### Scenario: Encrypted microphone track is published
- **WHEN** an automatic recording is enabled and a participant publishes an encrypted audio track
- **THEN** the track is not recorded as Opus/Ogg and eligible clear audio tracks continue recording

### Requirement: Egress identifies partial output
The system SHALL omit encrypted tracks from room-composite Egress and SHALL identify a completed output as partial when one or more encrypted tracks were omitted.

#### Scenario: Clear and encrypted tracks are captured together
- **WHEN** an Egress job captures at least one supported clear track and one or more encrypted tracks
- **THEN** the encrypted tracks are omitted, the clear tracks are composed, and the Egress result identifies the output as partial and explains why

### Requirement: Egress fails when no clear media is recordable
The system SHALL fail a room-composite Egress job explicitly when no supported clear media remains to produce a usable output.

#### Scenario: Every available media track is encrypted
- **WHEN** an Egress job stops without receiving any supported clear media
- **THEN** the job reports failure and does not report a successful empty or ciphertext-derived recording
