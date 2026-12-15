// USB <-> UART passthrough for the Milk-V Duo console (115200 8N1).
// Board: Arduino Leonardo (ATmega32U4). Serial = USB CDC, Serial1 = pins 0 (RX) / 1 (TX).
// Wiring: Duo TX (pin 16) -> Leonardo pin 0 (direct; 3.3 V reads as high).
//         Leonardo pin 1 -> 1k -> Duo RX (pin 17), Duo RX -> 2k -> GND (5 V -> ~3.3 V).
//         GND -> GND (Duo pin 18). Leave the Arduino's 5V/3V3 unconnected.

void setup() {
  Serial.begin(115200);   // USB side; baud is ignored by CDC
  Serial1.begin(115200);  // Duo side
  pinMode(LED_BUILTIN, OUTPUT);
}

void loop() {
  // Duo -> PC. Never block: drop bytes when the USB buffer is full
  // or the USB buffer is full, so the USB side always stays responsive.
  while (Serial1.available()) {
    int c = Serial1.read();
    if (Serial.availableForWrite() > 0) Serial.write(c);  // no `if (Serial)`: it delays 10 ms
    digitalWrite(LED_BUILTIN, HIGH);
  }
  while (Serial.available()) {         // PC -> Duo
    Serial1.write(Serial.read());
  }
  digitalWrite(LED_BUILTIN, LOW);
}
