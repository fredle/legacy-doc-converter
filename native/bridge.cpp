// The bridge between the Document Liberation Project readers and Rust.
//
// libwpd (WordPerfect) and libwps (Works, Lotus 1-2-3, Quattro Pro and a
// few more) describe a document as a series of librevenge callbacks
// ("open a paragraph with these properties", "insert this text", "open a
// sheet cell"). This file implements librevenge's text and spreadsheet
// interfaces and writes every callback, with its property list, as one JSON
// line. Rust reads those lines back (src/events.rs) and builds its own model
// of the document, which the writers turn into DOCX, PDF, XLSX and so on.
//
// Nothing here throws across the C boundary: every entry point catches.

#include <cstddef>
#include <cstdio>
#include <string>

#include <librevenge/librevenge.h>
#include <librevenge-stream/librevenge-stream.h>
#include <libwpd/libwpd.h>
#include <libwps/libwps.h>

namespace
{

void appendJsonString(std::string &out, const char *s)
{
	out += '"';
	for (const unsigned char *p = reinterpret_cast<const unsigned char *>(s); *p; ++p)
	{
		const unsigned char c = *p;
		switch (c)
		{
		case '"':
			out += "\\\"";
			break;
		case '\\':
			out += "\\\\";
			break;
		case '\n':
			out += "\\n";
			break;
		case '\r':
			out += "\\r";
			break;
		case '\t':
			out += "\\t";
			break;
		default:
			if (c < 0x20)
			{
				char buf[8];
				std::snprintf(buf, sizeof(buf), "\\u%04x", c);
				out += buf;
			}
			else
				out += static_cast<char>(c);
		}
	}
	out += '"';
}

void appendPropList(std::string &out, const librevenge::RVNGPropertyList &props);

void appendVector(std::string &out, const librevenge::RVNGPropertyListVector &vec)
{
	out += '[';
	for (unsigned long i = 0; i < vec.count(); ++i)
	{
		if (i)
			out += ',';
		appendPropList(out, vec[i]);
	}
	out += ']';
}

void appendPropList(std::string &out, const librevenge::RVNGPropertyList &props)
{
	out += '{';
	bool first = true;
	librevenge::RVNGPropertyList::Iter i(props);
	for (i.rewind(); i.next();)
	{
		// Embedded pictures arrive as base64 text; they can be large and the
		// writers do not use them yet, so leave them out of the stream.
		const std::string key(i.key());
		if (key == "office:binary-data")
			continue;
		if (!first)
			out += ',';
		first = false;
		appendJsonString(out, i.key());
		out += ':';
		if (i.child())
			appendVector(out, *i.child());
		else if (i())
			appendJsonString(out, i()->getStr().cstr());
		else
			out += "null";
	}
	out += '}';
}

class Emitter
{
public:
	std::string out;

	void ev(const char *name)
	{
		out += "[\"";
		out += name;
		out += "\"]\n";
	}
	void ev(const char *name, const librevenge::RVNGPropertyList &props)
	{
		out += "[\"";
		out += name;
		out += "\",";
		appendPropList(out, props);
		out += "]\n";
	}
	void text(const char *name, const librevenge::RVNGString &text)
	{
		out += "[\"";
		out += name;
		out += "\",";
		appendJsonString(out, text.cstr());
		out += "]\n";
	}
};

// Callbacks both interfaces share, written once.
#define LDC_P(name) \
	void name(const librevenge::RVNGPropertyList &p) override { e.ev(#name, p); }
#define LDC_0(name) \
	void name() override { e.ev(#name); }
#define LDC_COMMON \
	LDC_P(setDocumentMetaData) LDC_P(startDocument) LDC_0(endDocument) \
	LDC_P(definePageStyle) LDC_P(defineEmbeddedFont) LDC_P(openPageSpan) LDC_0(closePageSpan) \
	LDC_P(openHeader) LDC_0(closeHeader) LDC_P(openFooter) LDC_0(closeFooter) \
	LDC_P(defineParagraphStyle) LDC_P(openParagraph) LDC_0(closeParagraph) \
	LDC_P(defineCharacterStyle) LDC_P(openSpan) LDC_0(closeSpan) \
	LDC_P(openLink) LDC_0(closeLink) \
	LDC_P(defineSectionStyle) LDC_P(openSection) LDC_0(closeSection) \
	LDC_0(insertTab) LDC_0(insertSpace) LDC_0(insertLineBreak) LDC_P(insertField) \
	void insertText(const librevenge::RVNGString &t) override { e.text("insertText", t); } \
	LDC_P(openOrderedListLevel) LDC_P(openUnorderedListLevel) \
	LDC_0(closeOrderedListLevel) LDC_0(closeUnorderedListLevel) \
	LDC_P(openListElement) LDC_0(closeListElement) \
	LDC_P(openFootnote) LDC_0(closeFootnote) LDC_P(openComment) LDC_0(closeComment) \
	LDC_P(openTextBox) LDC_0(closeTextBox) \
	LDC_P(openTable) LDC_P(openTableRow) LDC_0(closeTableRow) LDC_P(openTableCell) LDC_0(closeTableCell) \
	LDC_P(insertCoveredTableCell) LDC_0(closeTable) \
	LDC_P(openFrame) LDC_0(closeFrame) LDC_P(insertBinaryObject) LDC_P(insertEquation) \
	LDC_P(openGroup) LDC_0(closeGroup) LDC_P(defineGraphicStyle) \
	LDC_P(drawRectangle) LDC_P(drawEllipse) LDC_P(drawPolygon) LDC_P(drawPolyline) \
	LDC_P(drawPath) LDC_P(drawConnector)

class TextCollector : public librevenge::RVNGTextInterface
{
public:
	Emitter e;
	LDC_COMMON
	LDC_P(openEndnote) LDC_0(closeEndnote)
};

class SheetCollector : public librevenge::RVNGSpreadsheetInterface
{
public:
	Emitter e;
	LDC_COMMON
	LDC_P(defineSheetNumberingStyle) LDC_P(openSheet) LDC_0(closeSheet)
	LDC_P(openSheetRow) LDC_0(closeSheetRow) LDC_P(openSheetCell) LDC_0(closeSheetCell)
	LDC_P(defineChartStyle) LDC_P(openChart) LDC_0(closeChart)
	LDC_P(openChartTextObject) LDC_0(closeChartTextObject)
	LDC_P(openChartPlotArea) LDC_0(closeChartPlotArea)
	LDC_P(insertChartAxis) LDC_P(openChartSerie) LDC_0(closeChartSerie)
};

// What the file is, as far as the readers can tell.
enum Family { FAMILY_NONE = 0, FAMILY_WPD = 1, FAMILY_WPS = 2 };

struct Detected
{
	int family = FAMILY_NONE;
	int kind = 0;        // 0 text, 1 spreadsheet, 2 database
	int creator = -1;    // libwps::WPSCreator, or 100 + libwpd file format
	int encrypted = 0;   // 1 = needs a password
};

bool startsWithWpc(const unsigned char *data, size_t len)
{
	return len >= 4 && data[0] == 0xFF && data[1] == 'W' && data[2] == 'P' && data[3] == 'C';
}

Detected detect(const unsigned char *data, size_t len)
{
	Detected d;
	auto tryWpd = [&]() {
		librevenge::RVNGStringStream input(data, static_cast<unsigned int>(len));
		const libwpd::WPDConfidence c = libwpd::WPDocument::isFileFormatSupported(&input);
		if (c == libwpd::WPD_CONFIDENCE_NONE)
			return false;
		d.family = FAMILY_WPD;
		d.kind = 0;
		d.encrypted = (c == libwpd::WPD_CONFIDENCE_SUPPORTED_ENCRYPTION ||
		               c == libwpd::WPD_CONFIDENCE_UNSUPPORTED_ENCRYPTION) ? 1 : 0;
		return true;
	};
	auto tryWps = [&]() {
		librevenge::RVNGStringStream input(data, static_cast<unsigned int>(len));
		libwps::WPSKind kind = libwps::WPS_TEXT;
		libwps::WPSCreator creator = libwps::WPS_MSWORKS;
		bool needEncoding = false;
		const libwps::WPSConfidence c = libwps::WPSDocument::isFileFormatSupported(&input, kind, creator, needEncoding);
		if (c == libwps::WPS_CONFIDENCE_NONE)
			return false;
		d.family = FAMILY_WPS;
		d.kind = static_cast<int>(kind);
		d.creator = static_cast<int>(creator);
		d.encrypted = (c == libwps::WPS_CONFIDENCE_SUPPORTED_ENCRYPTION) ? 1 : 0;
		return true;
	};
	if (startsWithWpc(data, len))
	{
		if (tryWpd())
			return d;
	}
	if (tryWps())
		return d;
	tryWpd();
	return d;
}

} // anonymous namespace

extern "C" {

typedef void (*ldc_sink)(void *ctx, const char *bytes, size_t len);

// Status codes shared with src/engine.rs.
enum
{
	LDC_OK = 0,
	LDC_NOT_SUPPORTED = 1,
	LDC_PASSWORD_NEEDED = 2,
	LDC_PARSE_ERROR = 3,
	LDC_UNKNOWN_ERROR = 4,
	LDC_WRONG_PASSWORD = 5,
	LDC_ENCRYPTION_UNSUPPORTED = 6
};

int ldc_detect(const unsigned char *data, size_t len, int *family, int *kind, int *creator, int *encrypted)
{
	try
	{
		const Detected d = detect(data, len);
		*family = d.family;
		*kind = d.kind;
		*creator = d.creator;
		*encrypted = d.encrypted;
		return d.family == FAMILY_NONE ? LDC_NOT_SUPPORTED : LDC_OK;
	}
	catch (...)
	{
		return LDC_UNKNOWN_ERROR;
	}
}

// Parses the file and hands the event stream to `sink` in one piece.
// `password` may be null or empty.
int ldc_parse(const unsigned char *data, size_t len, const char *password, ldc_sink sink, void *ctx)
{
	try
	{
		const Detected d = detect(data, len);
		const char *pw = (password && *password) ? password : nullptr;
		if (d.family == FAMILY_NONE)
			return LDC_NOT_SUPPORTED;
		if (d.encrypted && !pw)
			return LDC_PASSWORD_NEEDED;
		librevenge::RVNGStringStream input(data, static_cast<unsigned int>(len));
		if (d.family == FAMILY_WPD)
		{
			if (pw && libwpd::WPDocument::verifyPassword(&input, pw) == libwpd::WPD_PASSWORD_MATCH_NONE)
				return LDC_WRONG_PASSWORD;
			input.seek(0, librevenge::RVNG_SEEK_SET);
			TextCollector collector;
			const libwpd::WPDResult r = libwpd::WPDocument::parse(&input, &collector, pw);
			switch (r)
			{
			case libwpd::WPD_OK:
				break;
			case libwpd::WPD_UNSUPPORTED_ENCRYPTION_ERROR:
				return LDC_ENCRYPTION_UNSUPPORTED;
			case libwpd::WPD_PASSWORD_MISSMATCH_ERROR:
				return pw ? LDC_WRONG_PASSWORD : LDC_PASSWORD_NEEDED;
			case libwpd::WPD_PARSE_ERROR:
			case libwpd::WPD_OLE_ERROR:
			case libwpd::WPD_FILE_ACCESS_ERROR:
				return LDC_PARSE_ERROR;
			default:
				return LDC_UNKNOWN_ERROR;
			}
			sink(ctx, collector.e.out.data(), collector.e.out.size());
			return LDC_OK;
		}
		libwps::WPSResult r;
		std::string out;
		if (d.kind == libwps::WPS_TEXT)
		{
			TextCollector collector;
			r = libwps::WPSDocument::parse(&input, &collector, pw ? pw : "", "");
			out.swap(collector.e.out);
		}
		else
		{
			SheetCollector collector;
			r = libwps::WPSDocument::parse(&input, &collector, pw ? pw : "", "");
			out.swap(collector.e.out);
		}
		switch (r)
		{
		case libwps::WPS_OK:
			break;
		case libwps::WPS_ENCRYPTION_ERROR:
			return pw ? LDC_WRONG_PASSWORD : LDC_PASSWORD_NEEDED;
		case libwps::WPS_PARSE_ERROR:
		case libwps::WPS_OLE_ERROR:
		case libwps::WPS_FILE_ACCESS_ERROR:
			return LDC_PARSE_ERROR;
		default:
			return LDC_UNKNOWN_ERROR;
		}
		sink(ctx, out.data(), out.size());
		return LDC_OK;
	}
	catch (...)
	{
		return LDC_UNKNOWN_ERROR;
	}
}

// Hands `sink` the bytes of one stream inside an OLE compound file (used for
// the "Workbook" stream of Works .xlr files). Returns 0 when found.
int ldc_ole_stream(const unsigned char *data, size_t len, const char *name, ldc_sink sink, void *ctx)
{
	try
	{
		librevenge::RVNGStringStream input(data, static_cast<unsigned int>(len));
		if (!input.isStructured() || !input.existsSubStream(name))
			return LDC_NOT_SUPPORTED;
		librevenge::RVNGInputStream *sub = input.getSubStreamByName(name);
		if (!sub)
			return LDC_NOT_SUPPORTED;
		std::string out;
		while (!sub->isEnd())
		{
			unsigned long read = 0;
			const unsigned char *chunk = sub->read(65536, read);
			if (!chunk || read == 0)
				break;
			out.append(reinterpret_cast<const char *>(chunk), read);
		}
		delete sub;
		sink(ctx, out.data(), out.size());
		return LDC_OK;
	}
	catch (...)
	{
		return LDC_UNKNOWN_ERROR;
	}
}

} // extern "C"
