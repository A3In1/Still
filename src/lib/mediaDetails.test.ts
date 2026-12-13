import { describe, expect, it } from 'vitest';
import { cameraName, cameraRows, descriptionRows, exposureLine, imageRows, locationRows, timeZone, videoRows } from './mediaDetails';

describe('cameraName', () => {
  it('prefixes the brand only when the model leaves it out', () => {
    expect(cameraName({ make: 'Apple', model: 'iPhone 16' })).toBe('iPhone 16');
    expect(cameraName({ make: 'Canon', model: 'Canon EOS R5' })).toBe('Canon EOS R5');
    expect(cameraName({ make: 'NIKON CORPORATION', model: 'Z 6' })).toBe('Nikon Z 6');
    expect(cameraName({ make: 'Google', model: 'Pixel 8' })).toBe('Google Pixel 8');
  });
  it('falls back to the make, or nothing', () => {
    expect(cameraName({ make: ' Sony ' })).toBe('Sony');
    expect(cameraName({ make: '', model: '  ' })).toBeNull();
    expect(cameraName({})).toBeNull();
  });
});

describe('exposureLine', () => {
  it('formats aperture, shutter and ISO', () => {
    expect(exposureLine({ f_number: 1.6, exposure_time: 0.04, iso: 500 })).toBe('ƒ/1.6 · 1/25 s · ISO 500');
    expect(exposureLine({ exposure_time: 2.5 })).toBe('2.5 s');
  });
  it('drops missing, zero and non-numeric values', () => {
    expect(exposureLine({ f_number: 0, exposure_time: '1/25', iso: NaN })).toBeNull();
  });
});

describe('cameraRows', () => {
  const rows = (d: Record<string, unknown>) => Object.fromEntries(cameraRows(d).map((r) => [r.label, r.value]));

  it('strips the repeated iPhone model from the lens', () => {
    expect(rows({ model: 'iPhone 16', lens_make: 'Apple', lens_model: 'iPhone 16 back dual wide camera 5.96mm f/1.6' }).Lens)
      .toBe('Back dual wide camera 5.96mm f/1.6');
    expect(rows({ lens_make: 'Sigma', lens_model: '35mm F1.4 DG' }).Lens).toBe('Sigma 35mm F1.4 DG');
  });

  it('shows the 35 mm equivalent only when it differs', () => {
    expect(rows({ focal_length: 5.96, focal_length_35mm: 26 })['Focal length']).toBe('5.96 mm (26 mm equiv.)');
    expect(rows({ focal_length: 50, focal_length_35mm: 50 })['Focal length']).toBe('50 mm');
    expect(rows({ focal_length_35mm: 26 })['Focal length']).toBe('26 mm equiv.');
  });

  it('reads the flash bits and skips cameras without a flash', () => {
    expect(rows({ flash: 0x19 }).Flash).toBe('Fired');
    expect(rows({ flash: 0x10 }).Flash).toBe('Did not fire');
    expect(rows({ flash: 0x20 }).Flash).toBeUndefined();
  });

  it('maps enums and leaves out meaningless values', () => {
    expect(rows({ metering_mode: 5, exposure_program: 3, white_balance: 0, exposure_bias: -0.7, digital_zoom: 1.0 })).toEqual({
      Metering: 'Matrix', Mode: 'Aperture priority', 'White balance': 'Auto', 'Exposure bias': '-0.7 EV'
    });
    expect(cameraRows({ metering_mode: 99, exposure_bias: 0.01, subject_distance: 4294967295, software: ' ' })).toEqual([]);
  });
});

describe('videoRows', () => {
  it('names codecs and formats rates', () => {
    expect(videoRows({ codec: 'hvc1', frame_rate: 12.5, video_bitrate: 12_400_000, hdr_video: true, audio_channels: 2, audio_sample_rate: 44100 })).toEqual([
      { label: 'Codec', value: 'HEVC (H.265)' },
      { label: 'Frame rate', value: '12.5 fps' },
      { label: 'Bitrate', value: '12.4 Mbps' },
      { label: 'Dynamic range', value: 'HDR' },
      { label: 'Audio', value: 'Stereo · 44.1 kHz' }
    ]);
    expect(videoRows({ codec: 'xyz1', frame_rate: 30, video_bitrate: 800_000, audio_channels: 6 })).toEqual([
      { label: 'Codec', value: 'XYZ1' },
      { label: 'Frame rate', value: '30 fps' },
      { label: 'Bitrate', value: '800 kbps' },
      { label: 'Audio', value: '6 channels' }
    ]);
  });
  // Current behaviour: a rate within 0.05 of a whole number is rounded, so 23.976 and 29.97 lose
  // their fraction but 59.94 keeps it. Raised in the PR that added these tests.
  it('rounds frame rates within 0.05 of a whole number', () => {
    expect(videoRows({ frame_rate: 23.976 })).toEqual([{ label: 'Frame rate', value: '24 fps' }]);
    expect(videoRows({ frame_rate: 29.97 })).toEqual([{ label: 'Frame rate', value: '30 fps' }]);
    expect(videoRows({ frame_rate: 59.94 })).toEqual([{ label: 'Frame rate', value: '59.94 fps' }]);
  });
});

describe('imageRows', () => {
  it('joins bit depth and colour model', () => {
    expect(imageRows({ bit_depth: 8, color_model: 'RGB', dpi: 72 })).toEqual([
      { label: 'Color', value: '8-bit RGB' }, { label: 'Resolution', value: '72 dpi' }
    ]);
    expect(imageRows({ color_model: 'Gray' })).toEqual([{ label: 'Color', value: 'Gray' }]);
    expect(imageRows({ dpi: 0 })).toEqual([]);
  });
});

describe('locationRows', () => {
  it('formats altitude and compass direction', () => {
    expect(locationRows({ altitude: -12.4, direction: 359 })).toEqual([
      { label: 'Altitude', value: '12 m below sea level' }, { label: 'Facing', value: '359° N' }
    ]);
    expect(locationRows({ altitude: 0, direction: 135 }).map((r) => r.value)).toEqual(['0 m above sea level', '135° SE']);
    expect(locationRows({ direction: -90 })[0].value).toBe('-90° W');
  });
});

describe('descriptionRows', () => {
  it('accepts keywords as a list or a string', () => {
    expect(descriptionRows({ keywords: ['cat', ' ', 3, 'sofa'] })).toEqual([{ label: 'Keywords', value: 'cat, sofa' }]);
    expect(descriptionRows({ keywords: 'cat' })).toEqual([{ label: 'Keywords', value: 'cat' }]);
    expect(descriptionRows({ keywords: [' '] })).toEqual([]);
  });
});

describe('timeZone', () => {
  it('accepts only ±HH:MM offsets', () => {
    expect(timeZone({ offset_time: '+05:30' })).toBe('UTC+05:30');
    expect(timeZone({ offset_time: '5:30' })).toBeNull();
    expect(timeZone({})).toBeNull();
  });
});
