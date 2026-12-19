// Shared TypeScript/TSX AST helper backed by @babel/parser for build and i18n scripts.
// Replaces the removed TypeScript JavaScript compiler API under TypeScript 7.
import { parse } from "@babel/parser";

const SKIP_KEYS = new Set([
  "type",
  "start",
  "end",
  "loc",
  "extra",
  "leadingComments",
  "trailingComments",
  "innerComments",
  "comments",
  "tokens",
  "errors",
  "range",
]);

const FUNCTION_LIKE_TYPES = new Set([
  "FunctionDeclaration",
  "FunctionExpression",
  "ArrowFunctionExpression",
  "ObjectMethod",
  "ClassMethod",
  "ClassPrivateMethod",
]);

const LOGICAL_OPERATORS = new Set(["&&", "||", "??"]);
const EQUALITY_OPERATORS = new Set(["===", "!==", "==", "!="]);

// TS* AST nodes that wrap runtime value expressions or declarations rather than type positions.
const TS_VALUE_WRAPPER_TYPES = new Set([
  "TSAsExpression",
  "TSSatisfiesExpression",
  "TSTypeAssertion",
  "TSNonNullExpression",
  "TSInstantiationExpression",
  "TSParameterProperty",
  "TSEnumDeclaration",
  "TSEnumMember",
  "TSModuleDeclaration",
  "TSModuleBlock",
  "TSExportAssignment",
  "TSImportEqualsDeclaration",
  "TSExternalModuleReference",
]);

function isAstNode(value) {
  return Boolean(value && typeof value === "object" && typeof value.type === "string");
}

function attachParents(node, parent) {
  Object.defineProperty(node, "parent", {
    value: parent,
    writable: true,
    configurable: true,
    enumerable: false,
  });
  forEachChild(node, (child) => attachParents(child, node));
}

export function parseSource(src, { tsx = false } = {}) {
  const ast = parse(src, {
    sourceType: "module",
    plugins: tsx ? ["typescript", "jsx"] : ["typescript"],
    createParenthesizedExpressions: true,
  });
  attachParents(ast.program, null);
  return ast.program;
}

export function forEachChild(node, cb) {
  if (!isAstNode(node)) return;
  for (const key of Object.keys(node)) {
    if (SKIP_KEYS.has(key)) continue;
    const value = node[key];
    if (Array.isArray(value)) {
      for (const item of value) {
        if (isAstNode(item)) cb(item);
      }
    } else if (isAstNode(value)) {
      cb(value);
    }
  }
}

export function getText(node, src) {
  return src.slice(node.start, node.end);
}

export function getLine(node) {
  return node.loc.start.line;
}

export function isIdentifier(node) {
  return node?.type === "Identifier";
}

export function isStringLiteral(node) {
  return node?.type === "StringLiteral";
}

export function isNoSubstitutionTemplateLiteral(node) {
  return node?.type === "TemplateLiteral" && node.expressions.length === 0;
}

export function isStaticString(node) {
  return isStringLiteral(node) || isNoSubstitutionTemplateLiteral(node);
}

export function staticStringValue(node) {
  if (isStringLiteral(node)) return node.value;
  if (isNoSubstitutionTemplateLiteral(node)) {
    return node.quasis[0]?.value?.cooked ?? node.quasis[0]?.value?.raw ?? "";
  }
  return "";
}

export function isTemplateExpression(node) {
  return node?.type === "TemplateLiteral" && node.expressions.length > 0;
}

export function isJsxText(node) {
  return node?.type === "JSXText";
}

export function isJsxElement(node) {
  return node?.type === "JSXElement" && !node.openingElement?.selfClosing;
}

export function isJsxSelfClosingElement(node) {
  return node?.type === "JSXElement" && Boolean(node.openingElement?.selfClosing);
}

export function isJsxFragment(node) {
  return node?.type === "JSXFragment";
}

export function isJsxExpression(node) {
  return node?.type === "JSXExpressionContainer";
}

export function getJsxExpression(node) {
  if (!isJsxExpression(node)) return null;
  if (!node.expression || node.expression.type === "JSXEmptyExpression") return null;
  return node.expression;
}

export function isJsxAttribute(node) {
  return node?.type === "JSXAttribute";
}

export function isFunctionLike(node) {
  return Boolean(node && FUNCTION_LIKE_TYPES.has(node.type));
}

export function isArrowOrFunctionExpression(node) {
  return node?.type === "ArrowFunctionExpression" || node?.type === "FunctionExpression";
}

export function isParenthesizedExpression(node) {
  return node?.type === "ParenthesizedExpression";
}

export function isConditionalExpression(node) {
  return node?.type === "ConditionalExpression";
}

export function isLogicalExpression(node) {
  return node?.type === "LogicalExpression" && LOGICAL_OPERATORS.has(node.operator);
}

export function isEqualityBinaryExpression(node) {
  return node?.type === "BinaryExpression" && EQUALITY_OPERATORS.has(node.operator);
}

export function isCallExpression(node) {
  return node?.type === "CallExpression" || node?.type === "OptionalCallExpression";
}

export function isNewExpression(node) {
  return node?.type === "NewExpression";
}

export function isPropertyAccess(node) {
  return (
    (node?.type === "MemberExpression" || node?.type === "OptionalMemberExpression") &&
    !node.computed &&
    node.property?.type === "Identifier"
  );
}

export function isElementAccess(node) {
  return (
    (node?.type === "MemberExpression" || node?.type === "OptionalMemberExpression") &&
    Boolean(node.computed)
  );
}

export function isPropertyAssignment(node) {
  return node?.type === "ObjectProperty";
}

export function isTaggedTemplateExpression(node) {
  return node?.type === "TaggedTemplateExpression";
}

export function isImportOrExportFrom(node) {
  return (
    node?.type === "ImportDeclaration" ||
    node?.type === "ExportAllDeclaration" ||
    (node?.type === "ExportNamedDeclaration" && node.source != null)
  );
}

export function isTypeNode(node) {
  return Boolean(node && typeof node.type === "string" && node.type.startsWith("TS") && !TS_VALUE_WRAPPER_TYPES.has(node.type));
}

export function isSwitchCaseTest(parent, node) {
  return parent?.type === "SwitchCase" && parent.test === node;
}

export function isEnumMember(node) {
  return node?.type === "TSEnumMember";
}

export function isTemplateExpressionChild(parent, node) {
  return parent?.type === "TemplateLiteral" && Array.isArray(parent.expressions) && parent.expressions.includes(node);
}
