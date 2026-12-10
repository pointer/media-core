# Spec Delta

## Purpose

Defines how participants learn that MediaCore is recording a room through its standard LiveKit-compatible room status.

## ADDED Requirements

### Requirement: Room recording status reflects active capture
The system SHALL report `active_recording` as true while an automatic room recording or Egress capture is active, and false when neither is capturing media. It SHALL broadcast a standard room update whenever this value changes.

#### Scenario: Automatic room recording begins and ends
- **WHEN** a session enters or leaves policy-driven automatic recording
- **THEN** the room's `active_recording` state changes accordingly and clients receive a room update

#### Scenario: Egress starts and stops while automatic recording is inactive
- **WHEN** an Egress job begins or ends media capture
- **THEN** the room's `active_recording` state is true during capture and false after capture stops

#### Scenario: One recording source stops while another remains active
- **WHEN** automatic recording and Egress overlap and either one stops
- **THEN** `active_recording` remains true until both sources have stopped capturing

### Requirement: The front end shows recording status
The MediaCore front end SHALL visibly indicate when the current room is actively recording and SHALL clear the indicator when recording stops.

#### Scenario: Recording status is received
- **WHEN** the room reports `active_recording` as true or false
- **THEN** the visible recording indicator reflects that state without requiring a page reload
